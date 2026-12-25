import { forwardRef, memo, useCallback, useEffect, useImperativeHandle, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, Text, View, type AccessibilityActionEvent, type GestureResponderEvent } from 'react-native';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { contextRefsPlainText, parseImageMessage, parseRealtimeDelegation, summarizeText } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { nightClock } from '../features/night/model';
import { superficie } from '../theme/superficie';
import { haptic } from '../ui/haptics';
import { Icon } from '../ui/Icon';

/** Mensagem da pessoa na conversa: `index` é a linha dela na lista, e `at`, a hora em ms. */
export interface OwnMessage { id: string; index: number; at: number | null; text: string }
export interface MessageRailHandle { scrolled: () => void; stopWaiting: () => void }

interface Props {
  messages: readonly OwnMessage[];
  hasOlder: boolean;
  olderLoading: boolean;
  olderFailed: boolean;
  bottomInset: number;
  /** Distância a que a mensagem para do alto da tela depois do salto. */
  gap: number;
  /** Mede agora o topo das linhas em relação à tela; `null` antes de a lista existir. */
  measure: () => ((index: number) => number | undefined) | null;
  onJump: (id: string) => void;
  onLoadOlder: () => void;
}

const SHOWN_MS = 2_000;
const AXIS = 22;
const SPACING = 8;
const TICK = 18;
const MAX_TICKS = 12;
const PREVIEW = 80;
const LABEL_MAX = 140;
// Arredondamento da rolagem: a mensagem para a um ou dois pontos do lugar pedido.
const SAME_PLACE = 4;
// Dedo parado oscila um pouco; menos que isto não escolhe outra marca.
const TREMOR = 4;

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

export const ownMessageLabel = (text: string) =>
  summarizeText(contextRefsPlainText(parseRealtimeDelegation(text)?.input ?? parseImageMessage(text)?.caption ?? text), LABEL_MAX) || m.mobile_rail_attachment();

/** A última mensagem que já passou do alto da tela (-1 = nenhuma) e se é nela que a leitura está parada. */
export function placeOf(messages: readonly OwnMessage[], top: (index: number) => number | undefined, gap: number): { current: number; exact: boolean } {
  for (let i = messages.length - 1; i >= 0; i--) {
    const y = top(messages[i].index);
    if (y !== undefined && y <= gap + SAME_PLACE) return { current: i, exact: y >= gap - SAME_PLACE };
  }
  return { current: -1, exact: false };
}

/**
 * As mensagens da pessoa na margem direita: uma marca por mensagem (ou por trecho, quando são muitas) e as setas da anterior e
 * da próxima. Só aparece com a rolagem da pessoa e some pouco depois.
 */
export const MessageRail = memo(forwardRef<MessageRailHandle, Props>(function MessageRail(
  { messages, hasOlder, olderLoading, olderFailed, bottomInset, gap, measure, onJump, onLoadOlder }, ref,
) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [shown, setShown] = useState(false);
  const [height, setHeight] = useState(0);
  // Pelo id, e não pelo número: a parte antiga entra no começo da lista. `chosen`: a pessoa foi até ela, e o salto pode parar
  // antes, no fim da conversa; até a próxima rolagem vale a escolhida, e não a posição.
  const [place, setPlace] = useState<{ id: string | null; exact: boolean; chosen: boolean }>({ id: null, exact: false, chosen: false });
  // Também pelo id: a parte antiga pode entrar com o dedo parado na marca.
  const [heldId, setHeldId] = useState<string | null>(null);
  const holding = useRef<string | null>(null);
  // Primeira mensagem carregada quando a pessoa pediu a anterior a ela ('' = nenhuma); a página antiga ainda vem.
  const [waiting, setWaiting] = useState<string | null>(null);
  const busy = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  busy.current = heldId !== null || waiting !== null;
  useEffect(() => () => clearTimeout(timer.current), []);

  const wake = useCallback(() => {
    setShown(true);
    clearTimeout(timer.current);
    timer.current = setTimeout(function hide() {
      if (busy.current) timer.current = setTimeout(hide, SHOWN_MS);
      else setShown(false);
    }, SHOWN_MS);
  }, []);
  const locate = useCallback(() => {
    const top = measure();
    return top ? placeOf(messages, top, gap) : { current: -1, exact: false };
  }, [messages, measure, gap]);
  useImperativeHandle(ref, () => ({
    // Quem foi para outro lugar desiste da mensagem pedida; o impulso que ainda anda, não.
    stopWaiting: () => setWaiting(null),
    scrolled: () => {
      const { current, exact } = locate();
      const id = messages[current]?.id ?? null;
      setPlace((before) => (before.id === id && before.exact === exact && !before.chosen ? before : { id, exact, chosen: false }));
      wake();
    },
  }), [locate, messages, wake]);

  const go = useCallback((item: number) => {
    const { id } = messages[item];
    setWaiting(null);
    setPlace({ id, exact: true, chosen: true });
    onJump(id);
    wake();
  }, [messages, onJump, wake]);
  const at = place.id === null ? -1 : messages.findIndex((message) => message.id === place.id);
  const step = (side: -1 | 1) => {
    const { current, exact } = place.chosen && at >= 0 ? { current: at, exact: true } : locate();
    const to = side > 0 ? current + 1 : exact ? current - 1 : current;
    if (to >= 0 && to < messages.length) go(to);
    else if (side < 0 && hasOlder) { setWaiting(messages[0]?.id ?? ''); onLoadOlder(); }
    wake();
  };
  useEffect(() => {
    if (waiting === null || olderLoading) return;
    const first = waiting ? messages.findIndex((message) => message.id === waiting) : messages.length;
    if (first <= 0 && hasOlder && !olderFailed) { onLoadOlder(); return; }
    setWaiting(null);
    if (first <= 0) return;
    // A lista ainda vai medir as linhas que acabaram de entrar.
    requestAnimationFrame(() => go(first - 1));
  }, [waiting, olderLoading, olderFailed, hasOlder, messages, go, onLoadOlder]);

  const count = messages.length;
  // Antes da primeira medida, todas; com o teclado aberto, as que cabem.
  const room = height > 0 ? Math.max(1, Math.floor((height - 2 * (AXIS + SPACING)) / TICK)) : MAX_TICKS;
  const ticks = Math.min(count, MAX_TICKS, room);
  const tickOf = (item: number) => Math.floor((item * ticks) / count);
  const trackTop = (height - ticks * TICK) / 2;
  // `y` conta do alto da área: a trilha cresce e se recentra quando a parte antiga entra.
  const touch = useRef({ y: 0, page: 0, last: 0 });
  const itemAt = (e: GestureResponderEvent) =>
    clamp(Math.floor(((touch.current.y + e.nativeEvent.pageY - touch.current.page - trackTop) / (ticks * TICK)) * count), 0, count - 1);
  const hold = (id: string | null) => {
    if (id !== null && id !== holding.current) haptic.selection();
    holding.current = id;
    setHeldId(id);
  };
  const release = () => {
    const item = messages.findIndex((message) => message.id === holding.current);
    hold(null);
    if (item >= 0) go(item);
  };
  const onAction = (e: AccessibilityActionEvent) => step(e.nativeEvent.actionName === 'increment' ? 1 : -1);

  if (count < 2 && !hasOlder) return null;
  const canPrevious = hasOlder || at > 0 || (at === 0 && !place.exact);
  const canNext = at + 1 < count;
  const held = heldId === null ? -1 : messages.findIndex((message) => message.id === heldId);
  const lit = held >= 0 ? held : at;
  const preview = held >= 0 ? messages[held] : null;
  const arrow = (side: -1 | 1, enabled: boolean) => (
    <Pressable
      onPress={() => step(side)}
      disabled={!enabled || waiting !== null}
      hitSlop={side < 0 ? { top: AXIS, left: AXIS } : { bottom: AXIS, left: AXIS }}
      style={[styles.arrow, !enabled && styles.off]}
      accessibilityRole="button"
      accessibilityLabel={side < 0 ? m.mobile_rail_previous() : m.mobile_rail_next()}
      accessibilityState={{ disabled: !enabled, busy: side < 0 && waiting !== null }}
    >
      {side < 0 && waiting !== null ? <ActivityIndicator size="small" />
        : <Icon name={side < 0 ? 'ChevronUp' : 'ChevronDown'} size={14} color={theme.tokens.text.secondary} />}
    </Pressable>
  );
  return (
    <View style={[styles.area, { bottom: bottomInset }]} pointerEvents="box-none" onLayout={(e) => setHeight(e.nativeEvent.layout.height)}>
      {shown ? (
        <Animated.View entering={reduced ? undefined : FadeIn.duration(150)} exiting={reduced ? undefined : FadeOut.duration(250)}
          style={styles.column} pointerEvents="box-none">
          {arrow(-1, canPrevious)}
          {count > 0 ? (
            <View
              testID="message-rail"
              style={{ width: AXIS, height: ticks * TICK }}
              hitSlop={{ left: SPACING }}
              onStartShouldSetResponder={() => true}
              onResponderTerminationRequest={() => false}
              onResponderGrant={(e) => { touch.current = { y: trackTop + e.nativeEvent.locationY, page: e.nativeEvent.pageY, last: e.nativeEvent.pageY }; hold(messages[itemAt(e)].id); }}
              onResponderMove={(e) => { if (Math.abs(e.nativeEvent.pageY - touch.current.last) >= TREMOR) { touch.current.last = e.nativeEvent.pageY; hold(messages[itemAt(e)].id); } }}
              onResponderRelease={release}
              onResponderTerminate={() => hold(null)}
              accessible
              accessibilityRole="adjustable"
              accessibilityLabel={m.mobile_rail_label()}
              accessibilityValue={{ text: at < 0 ? '' : ownMessageLabel(messages[at].text) }}
              accessibilityActions={[{ name: 'increment' }, { name: 'decrement' }]}
              onAccessibilityAction={onAction}
            >
              {Array.from({ length: ticks }, (_, tick) => (
                <View key={tick} style={styles.tick} pointerEvents="none">
                  <View style={[styles.mark, lit >= 0 && tickOf(lit) === tick && styles.markLit]} />
                </View>
              ))}
            </View>
          ) : null}
          {arrow(1, canNext)}
        </Animated.View>
      ) : null}
      {shown && preview ? (
        <View style={[styles.previewBox, { top: clamp(trackTop + (tickOf(held) + 0.5) * TICK - PREVIEW / 2, 0, Math.max(0, height - PREVIEW)) }]} pointerEvents="none">
          <View style={styles.preview}>
            <Text style={styles.previewText} numberOfLines={2}>
              <Text style={styles.previewWho}>{[m.native_you(), preview.at === null ? '' : nightClock(preview.at / 1000)].filter(Boolean).join(' · ')}</Text>
              {`  ${ownMessageLabel(preview.text)}`}
            </Text>
          </View>
        </View>
      ) : null}
    </View>
  );
}));

const styles = StyleSheet.create((theme) => ({
  area: { position: 'absolute', top: 0, left: 0, right: 0 },
  column: { position: 'absolute', top: 0, bottom: 0, right: 0, width: AXIS, alignItems: 'center', justifyContent: 'center', gap: SPACING },
  arrow: {
    width: AXIS,
    height: AXIS,
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: superficie(theme, 0.9),
    alignItems: 'center',
    justifyContent: 'center',
  },
  off: { opacity: 0.4 },
  tick: { width: AXIS, height: TICK, alignItems: 'center', justifyContent: 'center' },
  mark: { width: 6, height: 3, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.text.muted },
  markLit: { width: 12, backgroundColor: theme.tokens.accent.base },
  previewBox: { position: 'absolute', right: AXIS + SPACING, height: PREVIEW, maxWidth: 250, justifyContent: 'center' },
  preview: {
    paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.md,
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: theme.tokens.bg.elevated,
  },
  previewText: { fontSize: theme.base.text.xs, color: theme.tokens.text.primary },
  previewWho: { fontWeight: theme.base.weight.semibold, color: theme.tokens.accent.base },
}));
