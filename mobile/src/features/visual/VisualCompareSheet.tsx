import { useCallback, useEffect, useMemo, useState, type ComponentProps, type ReactNode } from 'react';
import { Modal, Pressable, Text, View, type LayoutChangeEvent } from 'react-native';
import { Image } from 'expo-image';
import RNSlider from '@react-native-community/slider';
import { Gesture, GestureDetector, GestureHandlerRootView } from 'react-native-gesture-handler';
import Animated, { useAnimatedStyle, useSharedValue, withTiming } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { WebView } from 'react-native-webview';
import {
  errorText, openVisualInBrowser, setVisualMasks, visualCompareSource, visualImageSource, visualPath, visualPercent, visualSizeLabel,
  type VisualPair,
} from '@hangar/core';
import { thumbWidth } from '../../chat/thumbs';
import { useServers } from '../../stores/servers';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { SwipeCompare } from '../workReview/CompareCurtain';
import { VISUAL_CARD_THUMB } from './VisualCard';
import { applyVisualPair, useVisualStore, visualKey } from './store';
import * as m from '@hangar/core/src/paraglide/messages';

export type VisualMode = 'side' | 'swipe' | 'onion' | 'diff' | 'page';
const MODES: { v: VisualMode; label: () => string }[] = [
  { v: 'side', label: m.visual_mode_side },
  { v: 'swipe', label: m.visual_mode_swipe },
  { v: 'onion', label: m.visual_mode_onion },
  { v: 'diff', label: m.visual_mode_diff },
];
/** A comparação em HTML (página inteira, o que mudou marcado): só para o par que tem as duas cópias. */
const PAGE_MODE: { v: VisualMode; label: () => string } = { v: 'page', label: m.visual_page };
const MAX_ZOOM = 5;
const NO_PAIRS: VisualPair[] = [];

type Props = {
  serverId: string;
  name: string;
  /** Os pares que a folha percorre (os do cartão ou todos da sessão), lidos vivos do store pelo id. */
  ids: readonly string[];
  index: number;
  onIndex: (index: number) => void;
  onClose: () => void;
};

/**
 * Comparação de tela inteira do celular: quatro modos, zoom por pinça e anterior/próxima. As máscaras vindas
 * do servidor já estão desenhadas na diferença; aqui só se limpam.
 */
export function VisualCompareSheet({ serverId, name, ids, index, onIndex, onClose }: Props) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  const all = useVisualStore((s) => s.entries[visualKey(serverId, name)]?.listing?.pairs ?? NO_PAIRS);
  const pairs = useMemo(() => ids.flatMap((id) => all.filter((p) => p.id === id)), [all, ids]);
  const at = Math.max(0, Math.min(index, pairs.length - 1));
  const pair = pairs[at];
  const [mode, setMode] = useState<VisualMode>('swipe');
  const [opacity, setOpacity] = useState(50);
  const [box, setBox] = useState({ width: 0, height: 0 });
  const [clearing, setClearing] = useState(false);
  const [opening, setOpening] = useState(false);

  // O par sumiu da lista (servidor guardou só os mais novos): não há o que comparar.
  useEffect(() => { if (!pair) onClose(); }, [pair, onClose]);

  const onLayout = useCallback((e: LayoutChangeEvent) => {
    const { width, height } = e.nativeEvent.layout;
    setBox((prev) => (prev.width === Math.round(width) && prev.height === Math.round(height) ? prev
      : { width: Math.round(width), height: Math.round(height) }));
  }, []);
  const pick = (next: VisualMode) => { if (next !== mode) { haptic.selection(); setMode(next); } };
  const step = (dir: 1 | -1) => { haptic.selection(); onIndex((at + dir + pairs.length) % pairs.length); };

  const sources = useMemo(() => (server && pair ? {
    before: visualImageSource(server, name, pair, 'before'),
    after: visualImageSource(server, name, pair, 'after'),
    diff: visualImageSource(server, name, pair, 'diff'),
    // A miniatura do cartão já está no aparelho: aparece enquanto o original baixa.
    beforeThumb: visualImageSource(server, name, pair, 'before', thumbWidth(VISUAL_CARD_THUMB)),
    afterThumb: visualImageSource(server, name, pair, 'after', thumbWidth(VISUAL_CARD_THUMB)),
  } : null), [server, name, pair]);

  if (!pair || !server || !sources) return null;
  // Par sem a cópia em HTML (mais velho, ou a cópia falhou): a vista Página não existe para ele.
  const shown: VisualMode = mode === 'page' && !pair.html ? 'swipe' : mode;
  const pageSource = visualCompareSource(server, name, pair.id);
  const pageBase = pageSource.uri.split('?')[0]!;

  const openInBrowser = () => {
    if (opening) return;
    haptic.selection();
    setOpening(true);
    openVisualInBrowser(server, name, pair.id)
      .then(() => haptic.success(), (e: unknown) => toast.erro(errorText(e)))
      .finally(() => setOpening(false));
  };

  const clearMasks = () => {
    if (clearing) return;
    haptic.selection();
    setClearing(true);
    setVisualMasks(server, name, pair.id, [])
      .then((next) => { applyVisualPair(serverId, name, next); haptic.success(); },
        (e: unknown) => toast.erro(errorText(e)))
      .finally(() => setClearing(false));
  };

  const aspect = pair.height / pair.width;
  const gap = theme.base.space[2];
  // Lado a lado cabe as duas na largura; os outros modos usam a caixa inteira, sem passar da altura.
  const single = box.width > 0 && box.height > 0 ? Math.min(box.width, box.height / aspect) : 0;
  const half = box.width > 0 && box.height > 0 ? Math.min((box.width - gap) / 2, box.height / aspect) : 0;
  const width = shown === 'side' ? half * 2 + gap : single;
  const height = (shown === 'side' ? half : single) * aspect;
  const pct = visualPercent(pair.changed);
  const many = pairs.length > 1;
  const pad = theme.base.space[3];
  const safe = { paddingTop: Math.max(pad, insets.top), paddingBottom: Math.max(pad, insets.bottom),
    paddingLeft: Math.max(pad, insets.left), paddingRight: Math.max(pad, insets.right) };

  let content: ReactNode = null;
  if (width > 0 && height > 0) {
    if (shown === 'side') {
      content = (
        <VisualSideBySide gap={gap}
          before={<Image source={sources.before} placeholder={sources.beforeThumb} placeholderContentFit="fill" recyclingKey={sources.before.uri} contentFit="fill" style={{ width: half, height }} />}
          after={<Image source={sources.after} placeholder={sources.afterThumb} placeholderContentFit="fill" recyclingKey={sources.after.uri} contentFit="fill" style={{ width: half, height }} />} />
      );
    } else if (shown === 'swipe') {
      content = <SwipeCompare key={pair.id} before={sources.before} after={sources.after} beforePlaceholder={sources.beforeThumb} afterPlaceholder={sources.afterThumb} width={width} height={height}
        leftTag={m.work_review_before()} rightTag={m.work_review_after()} gesture="pinch" framed={false} />;
    } else if (shown === 'onion') {
      content = (
        <VisualOnion width={width} height={height} overStyle={{ opacity: opacity / 100 }} rightTag={m.visual_opacity_after({ pct: opacity })}
          before={<Image source={sources.before} placeholder={sources.beforeThumb} placeholderContentFit="fill" recyclingKey={sources.before.uri} contentFit="fill" style={{ width, height }} />}
          after={<Image source={sources.after} placeholder={sources.afterThumb} placeholderContentFit="fill" recyclingKey={sources.after.uri} contentFit="fill" style={{ width, height }} />} />
      );
    } else {
      content = <Image source={sources.diff} recyclingKey={sources.diff.uri} contentFit="fill" style={{ width, height }}
        accessibilityLabel={m.visual_diff_stat({ pct })} />;
    }
  }

  return (
    <Modal visible animationType="slide" statusBarTranslucent onRequestClose={onClose}>
      <GestureHandlerRootView style={[styles.root, safe]}>
        <View style={styles.top}>
          <Text style={styles.title} numberOfLines={1} ellipsizeMode="middle" accessibilityRole="header">{visualPath(pair.url)}</Text>
          {many ? <Text style={styles.position}>{m.work_review_position({ index: at + 1, total: pairs.length })}</Text> : null}
          <Pressable onPress={onClose} accessibilityRole="button" accessibilityLabel={m.native_close()}
            style={({ pressed }) => [styles.close, pressed && styles.pressed]}>
            <Text style={styles.closeText}>{m.native_close()}</Text>
          </Pressable>
        </View>

        <VisualModePicker mode={shown} onPick={pick} page={pair.html === true} />

        <View style={styles.stage} onLayout={onLayout}>
          {shown === 'page' ? (
            <WebView key={pair.id} source={pageSource} originWhitelist={['*']} startInLoadingState
              style={styles.page} accessibilityLabel={m.visual_page_hint()} setSupportMultipleWindows={false}
              // Só a comparação e as cópias dentro dela: link da página copiada não leva o WebView para outro site.
              onShouldStartLoadWithRequest={(req) => req.url.startsWith(pageBase) || req.url.startsWith('about:')}
              onError={() => toast.erro(m.visual_page_failed())}
              onHttpError={() => toast.erro(m.visual_page_failed())} />
          ) : content ? (
            <ZoomStage key={`${pair.id}:${shown}:${width}x${height}`} width={width} height={height} twoFingerPan={shown === 'swipe'}>{content}</ZoomStage>
          ) : null}
        </View>

        <View style={styles.control}>
          {shown === 'swipe' ? <Text style={styles.hint}>{m.work_review_drag_hint()}</Text> : null}
          {shown === 'page' ? (
            <Pressable onPress={openInBrowser} disabled={opening} accessibilityRole="button" accessibilityLabel={m.visual_open_browser_hint()}
              accessibilityState={{ busy: opening, disabled: opening }} style={({ pressed }) => [styles.action, pressed && styles.pressed, opening && styles.busy]}>
              <Icon name="Globe" size={15} color={theme.tokens.text.secondary} />
              <Text style={styles.actionText}>{m.visual_open_browser_pc()}</Text>
            </Pressable>
          ) : null}
          {shown === 'onion' ? (
            <View style={styles.sliderRow}>
              <Text style={styles.hint}>{m.work_review_before()}</Text>
              <RNSlider value={opacity} minimumValue={0} maximumValue={100} step={1}
                onValueChange={(v) => setOpacity(Math.round(v))}
                minimumTrackTintColor={theme.tokens.accent.base} maximumTrackTintColor={theme.tokens.border.strong}
                thumbTintColor={theme.tokens.accent.base} accessibilityLabel={m.visual_opacity_after({ pct: opacity })}
                style={styles.slider} />
              <Text style={styles.hint}>{m.work_review_after()}</Text>
            </View>
          ) : null}
          {shown === 'diff' ? (
            <View style={styles.diffInfo}>
              <VisualDiffStat pct={pct} regions={pair.regions.length} masks={pair.masks.length} />
              {pair.source === 'auto' ? <Text style={styles.note}>{m.visual_agent_note()}</Text> : null}
              {pair.masks.length ? (
                <Pressable onPress={clearMasks} disabled={clearing} accessibilityRole="button" accessibilityLabel={m.visual_mask_clear()}
                  accessibilityState={{ busy: clearing, disabled: clearing }} style={({ pressed }) => [styles.action, pressed && styles.pressed, clearing && styles.busy]}>
                  <Icon name="Eraser" size={15} color={theme.tokens.text.secondary} />
                  <Text style={styles.actionText}>{m.visual_mask_clear()}</Text>
                </Pressable>
              ) : null}
            </View>
          ) : null}
        </View>

        <VisualSizes pair={pair} />

        {many ? (
          <View style={styles.nav}>
            <Pressable onPress={() => step(-1)} style={({ pressed }) => [styles.navButton, pressed && styles.pressed]}
              accessibilityRole="button" accessibilityLabel={m.work_review_previous_short()}>
              <Icon name="ChevronLeft" size={16} color={theme.tokens.text.primary} />
              <Text style={styles.navText}>{m.work_review_previous_short()}</Text>
            </Pressable>
            <Pressable onPress={() => step(1)} style={({ pressed }) => [styles.navButton, pressed && styles.pressed]}
              accessibilityRole="button" accessibilityLabel={m.work_review_next_short()}>
              <Text style={styles.navText}>{m.work_review_next_short()}</Text>
              <Icon name="ChevronRight" size={16} color={theme.tokens.text.primary} />
            </Pressable>
          </View>
        ) : null}
        <Text style={styles.pinch}>{m.visual_pinch_hint()}</Text>
      </GestureHandlerRootView>
    </Modal>
  );
}

/** Os quatro modos; a novidade da atualização desenha o mesmo seletor andando sozinho. */
export function VisualModePicker({ mode, onPick, page = false }: { mode: VisualMode; onPick: (mode: VisualMode) => void; page?: boolean }) {
  const modes = page ? [...MODES, PAGE_MODE] : MODES;
  return (
    <View style={styles.modes} accessibilityRole="radiogroup" accessibilityLabel={m.visual_title()}>
      {modes.map((o) => {
        const on = o.v === mode;
        return (
          <Pressable key={o.v} onPress={() => onPick(o.v)} accessibilityRole="radio" accessibilityLabel={o.label()}
            accessibilityState={{ selected: on }} style={[styles.mode, on && styles.modeOn]}>
            <Text style={[styles.modeText, on && styles.modeTextOn]} numberOfLines={1} adjustsFontSizeToFit>{o.label()}</Text>
          </Pressable>
        );
      })}
    </View>
  );
}

/** Lado a lado: as duas imagens (ou desenhos) com as etiquetas de antes e depois. */
export function VisualSideBySide({ before, after, gap }: { before: ReactNode; after: ReactNode; gap: number }) {
  return (
    <View style={[styles.sideRow, { gap }]}>
      <View>
        {before}
        <Text style={[styles.tag, styles.tagLeft]}>{m.work_review_before()}</Text>
      </View>
      <View>
        {after}
        <Text style={[styles.tag, styles.tagRight]}>{m.work_review_after()}</Text>
      </View>
    </View>
  );
}

/** Sobrepor: o depois por cima do antes; `overStyle` leva a opacidade, também animada. */
export function VisualOnion({ before, after, width, height, overStyle, rightTag }: {
  before: ReactNode;
  after: ReactNode;
  width: number;
  height: number;
  overStyle: ComponentProps<typeof Animated.View>['style'];
  rightTag: string;
}) {
  return (
    <View style={{ width, height }}>
      {before}
      <Animated.View style={[styles.over, { width, height }, overStyle]}>{after}</Animated.View>
      <Text style={[styles.tag, styles.tagLeft]}>{m.work_review_before()}</Text>
      <Text style={[styles.tag, styles.tagRight]}>{rightTag}</Text>
    </View>
  );
}

/** "14% da tela mudou · 2 regiões · 1 área mascarada". */
export function VisualDiffStat({ pct, regions, masks }: { pct: string; regions: number; masks: number }) {
  const count = regions === 1 ? m.visual_regions_one() : m.visual_regions({ count: regions });
  const masked = masks === 0 ? null : masks === 1 ? m.visual_masked_one() : m.visual_masked({ count: masks });
  return (
    <Text style={styles.stat}>
      {m.visual_diff_stat({ pct })}
      <Text style={styles.statMuted}>{` · ${count}${masked ? ` · ${masked}` : ''}`}</Text>
    </Text>
  );
}

/** "Antes · 1280×800 · 182 kB" e "Depois · 1280×800 · 190 kB · +4%". */
export function VisualSizes({ pair }: { pair: Pick<VisualPair, 'width' | 'height' | 'before_bytes' | 'after_bytes'> }) {
  return (
    <View style={styles.sizes}>
      <Text style={styles.size}>{m.visual_before_size({ size: visualSizeLabel(pair, 'before') })}</Text>
      <Text style={[styles.size, styles.sizeRight]}>{m.visual_after_size({ size: visualSizeLabel(pair, 'after') })}</Text>
    </View>
  );
}

/**
 * Zoom por pinça (até 5×) com panorâmica presa à imagem; toque duplo volta ao tamanho. No Arrastar o dedo
 * sozinho é da divisória: a panorâmica pede dois.
 */
function ZoomStage({ width, height, twoFingerPan, children }: { width: number; height: number; twoFingerPan: boolean; children: ReactNode }) {
  const scale = useSharedValue(1);
  const savedScale = useSharedValue(1);
  const tx = useSharedValue(0);
  const ty = useSharedValue(0);
  const savedX = useSharedValue(0);
  const savedY = useSharedValue(0);

  const clamp = (v: number, limit: number) => { 'worklet'; return Math.min(limit, Math.max(-limit, v)); };
  const limitX = (s: number) => { 'worklet'; return Math.max(0, (width * s - width) / 2); };
  const limitY = (s: number) => { 'worklet'; return Math.max(0, (height * s - height) / 2); };
  const settle = () => {
    'worklet';
    if (scale.value <= 1.05) {
      scale.value = withTiming(1);
      tx.value = withTiming(0);
      ty.value = withTiming(0);
      savedScale.value = 1;
      savedX.value = 0;
      savedY.value = 0;
      return;
    }
    savedScale.value = scale.value;
    // Diminuir o zoom encolhe o limite: a imagem volta a cobrir a caixa em vez de mostrar a borda.
    const x = clamp(tx.value, limitX(scale.value));
    const y = clamp(ty.value, limitY(scale.value));
    if (x !== tx.value) tx.value = withTiming(x);
    if (y !== ty.value) ty.value = withTiming(y);
    savedX.value = x;
    savedY.value = y;
  };
  const pinch = Gesture.Pinch()
    .onUpdate((e) => { scale.value = Math.min(MAX_ZOOM, Math.max(1, savedScale.value * e.scale)); })
    .onEnd(settle);
  const pan = Gesture.Pan().minPointers(twoFingerPan ? 2 : 1)
    .onUpdate((e) => {
      if (scale.value <= 1) return;
      tx.value = clamp(savedX.value + e.translationX, limitX(scale.value));
      ty.value = clamp(savedY.value + e.translationY, limitY(scale.value));
    })
    .onEnd(() => { savedX.value = tx.value; savedY.value = ty.value; });
  const reset = Gesture.Tap().numberOfTaps(2).onEnd((_e, success) => {
    if (!success) return;
    scale.value = withTiming(1);
    tx.value = withTiming(0);
    ty.value = withTiming(0);
    savedScale.value = 1;
    savedX.value = 0;
    savedY.value = 0;
  });
  const gesture = Gesture.Race(Gesture.Simultaneous(pinch, pan), reset);
  const zoomed = useAnimatedStyle(() => ({ transform: [{ translateX: tx.value }, { translateY: ty.value }, { scale: scale.value }] }));
  return (
    <GestureDetector gesture={gesture}>
      <View collapsable={false} style={[styles.zoomBox, { width, height }]}>
        <Animated.View style={[{ width, height }, zoomed]}>{children}</Animated.View>
      </View>
    </GestureDetector>
  );
}

const styles = StyleSheet.create((theme) => ({
  root: { flex: 1, gap: theme.base.space[3], backgroundColor: theme.tokens.bg.surface },
  page: { flex: 1, alignSelf: 'stretch', backgroundColor: theme.tokens.bg.surface },
  top: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  title: { flex: 1, minWidth: 0, ...theme.type.mono, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  position: { ...theme.type.meta, color: theme.tokens.text.muted },
  close: { minHeight: 44, minWidth: 44, justifyContent: 'center', alignItems: 'center', paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: theme.tokens.border.default },
  closeText: { ...theme.type.control, color: theme.tokens.text.primary },
  pressed: { backgroundColor: theme.tokens.fillSubtle },
  busy: { opacity: 0.5 },
  modes: { flexDirection: 'row', padding: theme.base.space[0.5], gap: theme.base.space[0.5], borderRadius: theme.base.radius.sm,
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.fillSubtle },
  mode: { flex: 1, minHeight: 44, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[1],
    borderRadius: theme.base.radius.xs },
  modeOn: { backgroundColor: theme.tokens.accent.dim },
  modeText: { ...theme.type.meta, color: theme.tokens.text.secondary },
  modeTextOn: { fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  stage: { flex: 1, minHeight: 0, alignItems: 'center', justifyContent: 'center', overflow: 'hidden', borderRadius: theme.base.radius.sm,
    backgroundColor: theme.tokens.bg.base },
  zoomBox: { overflow: 'hidden' },
  sideRow: { flexDirection: 'row' },
  over: { position: 'absolute', left: 0, top: 0 },
  tag: { position: 'absolute', top: theme.base.space[2], overflow: 'hidden', ...theme.type.caption, color: theme.ink.onAccent,
    paddingHorizontal: theme.base.space[1.5], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.xs,
    backgroundColor: theme.ink.scrim },
  tagLeft: { left: theme.base.space[2] },
  tagRight: { right: theme.base.space[2] },
  control: { alignItems: 'center', gap: theme.base.space[1] },
  hint: { ...theme.type.caption, color: theme.tokens.text.muted, textAlign: 'center' },
  sliderRow: { alignSelf: 'stretch', flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  slider: { flex: 1, height: 44 },
  diffInfo: { alignSelf: 'stretch', alignItems: 'center', gap: theme.base.space[1] },
  stat: { ...theme.type.label, fontWeight: theme.base.weight.semibold, color: theme.tokens.status.warning, textAlign: 'center' },
  statMuted: { fontWeight: theme.base.weight.normal, color: theme.tokens.text.muted },
  note: { ...theme.type.caption, color: theme.tokens.text.muted, textAlign: 'center' },
  action: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: theme.tokens.border.default },
  actionText: { ...theme.type.control, color: theme.tokens.text.primary },
  sizes: { flexDirection: 'row', justifyContent: 'space-between', gap: theme.base.space[3] },
  size: { flexShrink: 1, ...theme.type.caption, color: theme.tokens.text.muted },
  sizeRight: { textAlign: 'right' },
  nav: { flexDirection: 'row', justifyContent: 'space-between', gap: theme.base.space[2] },
  navButton: { minHeight: 44, minWidth: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1],
    paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: theme.tokens.border.default },
  navText: { ...theme.type.control, color: theme.tokens.text.primary },
  pinch: { ...theme.type.caption, color: theme.tokens.text.muted, textAlign: 'center' },
}));
