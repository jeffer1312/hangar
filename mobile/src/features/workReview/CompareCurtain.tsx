import { useEffect, useState, type ReactNode } from 'react';
import { Modal, Pressable, Text, View, useWindowDimensions, type LayoutChangeEvent } from 'react-native';
import { Image, type ImageLoadEventData } from 'expo-image';
import { Gesture, GestureDetector, GestureHandlerRootView, ScrollView } from 'react-native-gesture-handler';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import Animated, { useAnimatedStyle, useSharedValue } from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

type Source = { uri: string; headers: Record<string, string> };

export type CurtainItem = {
  title: string;
  before: Source | null;
  after: Source | null;
  leftTag: string;
  rightTag: string;
  /** Altura ÷ largura, quando o conector disse o tamanho; sem ele vale o da imagem carregada. */
  aspect?: number;
};

type Props = { items: CurtainItem[]; index: number; onIndex: (index: number) => void; onClose: () => void };

const STEP = 0.1;

/**
 * Como o dedo mexe na divisória: `free` pega já no toque; `scroll` (tela cheia que rola) só com o dedo indo
 * para o lado; `pinch` (zoom por pinça por fora) só com um dedo, para o segundo ser da pinça.
 */
export type SwipeGesture = 'free' | 'scroll' | 'pinch';

/** Posição da divisória (0..1) e a porcentagem que o leitor de tela anuncia. */
export function useSwipeDivider() {
  const pos = useSharedValue(0.5);
  const [pct, setPct] = useState(50);
  return { pos, pct, setPct };
}
export type SwipeDivider = ReturnType<typeof useSwipeDivider>;

/**
 * A cortina em si: arrastar a divisória revela o depois sobre o antes. Sem `divider` ela guarda a própria posição
 * (remonte com `key` para voltar ao meio); com ele, a posição sobrevive à troca de lugar da cortina (tela cheia).
 */
export function SwipeCompare({ before, after, width, height, leftTag, rightTag, gesture = 'free', framed = true, onLoad, divider, drawing, beforePlaceholder, afterPlaceholder }: {
  before: Source | null;
  after: Source | null;
  /** Miniatura mostrada enquanto a imagem do lado baixa. */
  beforePlaceholder?: Source;
  afterPlaceholder?: Source;
  width: number;
  height: number;
  leftTag: string;
  rightTag: string;
  gesture?: SwipeGesture;
  /** Borda e canto arredondado; sem eles a imagem encosta na tela. */
  framed?: boolean;
  onLoad?: (side: 'before' | 'after', e: ImageLoadEventData) => void;
  divider?: SwipeDivider;
  /** Desenho no lugar de cada imagem: a novidade da atualização desenha a página em vez de buscá-la. */
  drawing?: (side: 'before' | 'after') => ReactNode;
}) {
  const own = useSwipeDivider();
  const { pos, pct, setPct } = divider ?? own;
  const size = useSharedValue(width);
  useEffect(() => { size.value = width; }, [width, size]);

  const follow = (x: number) => { 'worklet'; if (size.value > 0) pos.value = Math.min(1, Math.max(0, x / size.value)); };
  const settle = () => { 'worklet'; scheduleOnRN(setPct, Math.round(pos.value * 100)); };
  const scroll = gesture === 'scroll';
  const start = scroll
    ? Gesture.Pan().activeOffsetX([-8, 8]).failOffsetY([-8, 8]).onStart((e) => follow(e.x))
    : Gesture.Pan().minDistance(0).onBegin((e) => follow(e.x));
  const drag = (gesture === 'pinch' ? start.maxPointers(1) : start)
    .onUpdate((e) => follow(e.x))
    .onFinalize(settle);
  const pan = scroll ? Gesture.Race(drag, Gesture.Tap().onEnd((e) => { follow(e.x); settle(); })) : drag;
  const clip = useAnimatedStyle(() => ({ left: pos.value * size.value }));
  const shifted = useAnimatedStyle(() => ({ left: -pos.value * size.value }));
  const bar = useAnimatedStyle(() => ({ left: pos.value * size.value - 1 }));

  const adjust = (delta: number) => {
    const next = Math.min(1, Math.max(0, pos.value + delta));
    pos.value = next;
    setPct(Math.round(next * 100));
  };
  return (
    <GestureDetector gesture={pan}>
      <View style={[styles.curtain, !framed && styles.curtainFull, { width, height }]}
        accessible accessibilityRole="adjustable" accessibilityLabel={m.work_review_divider_label()}
        accessibilityValue={{ min: 0, max: 100, now: pct }}
        accessibilityActions={[{ name: 'increment' }, { name: 'decrement' }]}
        onAccessibilityAction={(e) => adjust(e.nativeEvent.actionName === 'increment' ? STEP : -STEP)}>
        {before ? drawing ? <View style={{ width, height }}>{drawing('before')}</View>
          : <Image source={before} placeholder={beforePlaceholder} placeholderContentFit="cover" recyclingKey={before.uri} contentFit="cover" contentPosition="top left"
            onLoad={onLoad ? (e) => onLoad('before', e) : undefined} style={{ width, height }} /> : null}
        {after ? <Animated.View style={[styles.clip, clip]}>
          <Animated.View style={[styles.shifted, { width, height }, shifted]}>
            {drawing ? <View style={{ width, height }}>{drawing('after')}</View>
              : <Image source={after} placeholder={afterPlaceholder} placeholderContentFit="cover" recyclingKey={after.uri} contentFit="cover" contentPosition="top left"
                onLoad={onLoad ? (e) => onLoad('after', e) : undefined} style={{ width, height }} />}
          </Animated.View>
        </Animated.View> : null}
        {after ? <Animated.View pointerEvents="none" style={[styles.bar, bar]} /> : null}
        <Text style={[styles.tag, styles.tagLeft]}>{leftTag}</Text>
        {after ? <Text style={[styles.tag, styles.tagRight]}>{rightTag}</Text> : null}
      </View>
    </GestureDetector>
  );
}

/** Cortina de antes e depois: arrastar a divisória revela um lado sobre o outro; anterior e próxima passam de item. */
export function CompareCurtain({ items, index, onIndex, onClose }: Props) {
  const { theme } = useUnistyles();
  const window = useWindowDimensions();
  const insets = useSafeAreaInsets();
  const item = items[index];
  const [box, setBox] = useState(0);
  const [full, setFull] = useState(false);
  const [stageHeight, setStageHeight] = useState(0);
  // A proporção vem da imagem que carregar, com a de antes na frente: item só com depois também tem tamanho.
  const [loaded, setLoaded] = useState<{ before?: number; after?: number }>({});
  const divider = useSwipeDivider();
  const { pos, setPct } = divider;

  // Cada item abre com a divisória no meio, como o desenho.
  useEffect(() => { pos.value = 0.5; setPct(50); setLoaded({}); }, [index, pos, setPct]);

  const aspect = item?.aspect ?? loaded.before ?? loaded.after ?? 9 / 16;
  const measure = (key: 'before' | 'after', e: ImageLoadEventData) => {
    const { width: w, height: h } = e.source;
    if (w > 0 && h > 0) setLoaded((prev) => (prev[key] === h / w ? prev : { ...prev, [key]: h / w }));
  };
  // Em pé a largura manda; deitado, a altura da tela limita e a imagem encolhe centrada. Em tela cheia a imagem ocupa
  // a largura inteira, como uma página, e o que passar da altura rola.
  const maxHeight = full ? stageHeight : window.height * 0.62;
  const imageWidth = box > 0 && maxHeight > 0 ? (full ? box : Math.min(box, maxHeight / aspect)) : 0;

  const step = (dir: 1 | -1) => { haptic.selection(); onIndex((index + dir + items.length) % items.length); };
  const onLayout = (e: LayoutChangeEvent) => {
    setBox(Math.round(e.nativeEvent.layout.width));
    setStageHeight(Math.round(e.nativeEvent.layout.height));
  };
  const pad = theme.base.space[3];
  const safe = { paddingTop: Math.max(pad, insets.top), paddingBottom: Math.max(pad, insets.bottom),
    paddingLeft: insets.left, paddingRight: insets.right };
  const edge = full ? { paddingHorizontal: pad } : null;
  if (!item) return null;
  const imageHeight = imageWidth * aspect;
  const many = items.length > 1;
  const curtain = (
    <SwipeCompare before={item.before} after={item.after} width={imageWidth} height={imageHeight} leftTag={item.leftTag}
      rightTag={item.rightTag} gesture={full ? 'scroll' : 'free'} framed={!full} onLoad={measure} divider={divider} />
  );

  return (
    <Modal visible transparent animationType="fade" statusBarTranslucent onRequestClose={onClose}>
      <GestureHandlerRootView style={[styles.root, full && styles.rootFull]}>
        <Pressable style={styles.backdrop} onPress={onClose} accessibilityRole="button" accessibilityLabel={m.native_close()} />
        <View style={[styles.card, full && [styles.cardFull, safe]]}>
          <View style={[styles.top, edge]}>
            <Text style={styles.title} accessibilityRole="header">{item.title}</Text>
            <Pressable onPress={() => { haptic.selection(); if (!full) setStageHeight(0); setFull((on) => !on); }} style={styles.iconButton} accessibilityRole="button"
              accessibilityLabel={full ? m.native_video_exit_fullscreen() : m.native_video_fullscreen()}>
              <Icon name={full ? 'Minimize2' : 'Maximize2'} size={18} color={theme.tokens.text.secondary} />
            </Pressable>
            <Pressable onPress={onClose} style={styles.iconButton} accessibilityRole="button" accessibilityLabel={m.native_close()}>
              <Icon name="X" size={20} color={theme.tokens.text.secondary} />
            </Pressable>
          </View>
          <View onLayout={onLayout} style={[styles.stage, full && styles.stageFull]}>
            {imageWidth > 0 ? (
              full ? <ScrollView key={index} style={styles.scrollFull} contentContainerStyle={styles.scrollContent}>{curtain}</ScrollView> : curtain
            ) : null}
          </View>
          {item.after ? <Text style={[styles.hint, edge]}>{m.work_review_drag_hint()}</Text> : null}
          {many ? (
            <View style={[styles.nav, edge]}>
              <Text style={styles.position}>{m.work_review_position({ index: index + 1, total: items.length })}</Text>
              <Pressable onPress={() => step(-1)} style={styles.navButton} accessibilityRole="button" accessibilityLabel={m.work_review_previous_short()}>
                <Icon name="ChevronLeft" size={16} color={theme.tokens.text.primary} />
                <Text style={styles.navText}>{m.work_review_previous_short()}</Text>
              </Pressable>
              <Pressable onPress={() => step(1)} style={styles.navButton} accessibilityRole="button" accessibilityLabel={m.work_review_next_short()}>
                <Text style={styles.navText}>{m.work_review_next_short()}</Text>
                <Icon name="ChevronRight" size={16} color={theme.tokens.text.primary} />
              </Pressable>
            </View>
          ) : null}
        </View>
      </GestureHandlerRootView>
    </Modal>
  );
}

const styles = StyleSheet.create((theme) => ({
  root: { flex: 1, justifyContent: 'center', padding: theme.base.space[4] },
  rootFull: { padding: 0 },
  backdrop: { ...StyleSheet.absoluteFillObject, backgroundColor: theme.ink.scrim },
  card: { gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderWidth: 1,
    borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.bg.surface },
  cardFull: { flex: 1, borderRadius: 0, borderWidth: 0 },
  top: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  title: { flex: 1, ...theme.type.label, color: theme.tokens.text.primary },
  iconButton: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  stage: { alignItems: 'center' },
  stageFull: { flex: 1, alignItems: 'stretch' },
  scrollFull: { flex: 1 },
  scrollContent: { flexGrow: 1, justifyContent: 'center', alignItems: 'center' },
  curtain: { position: 'relative', overflow: 'hidden', borderRadius: theme.base.radius.sm, borderWidth: 1,
    borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.bg.base },
  curtainFull: { borderRadius: 0, borderWidth: 0 },
  clip: { position: 'absolute', top: 0, bottom: 0, right: 0, overflow: 'hidden' },
  shifted: { position: 'absolute', top: 0 },
  bar: { position: 'absolute', top: 0, bottom: 0, width: 2, backgroundColor: theme.tokens.accent.base },
  tag: { position: 'absolute', top: theme.base.space[2], overflow: 'hidden', ...theme.type.caption, color: theme.ink.onAccent,
    paddingHorizontal: theme.base.space[1.5], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.xs,
    backgroundColor: theme.ink.scrim },
  tagLeft: { left: theme.base.space[2] },
  tagRight: { right: theme.base.space[2] },
  hint: { ...theme.type.caption, color: theme.tokens.text.muted, textAlign: 'center' },
  nav: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  position: { flex: 1, ...theme.type.meta, color: theme.tokens.text.muted },
  navButton: { minHeight: 44, minWidth: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1],
    paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: theme.tokens.border.default },
  navText: { ...theme.type.control, color: theme.tokens.text.primary },
}));
