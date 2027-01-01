import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { AccessibilityInfo, Keyboard, TextInput, View } from 'react-native';
import { Gesture } from 'react-native-gesture-handler';
import Animated, {
  measure, scrollTo, useAnimatedReaction, useAnimatedRef, useAnimatedScrollHandler, useAnimatedStyle, useFrameCallback, useReducedMotion, useSharedValue, withTiming, type SharedValue,
} from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import { StyleSheet } from 'react-native-unistyles';
import { MenuView } from '@react-native-menu/menu';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { EASE_OUT, usePalette } from './AssistantPageParts';
import { PieceCard, type PieceContent } from './BoardParts';
import { dropIndex, PIECE_GAP, pieceShift, slotTop } from './pieceDrag';
import * as m from '@hangar/core/src/paraglide/messages';

const HOLD_MS = 300;
const SHIFT_MS = 220;
/** A faixa do alto e do pé em que a lista rola sozinha com a peça na mão. */
const EDGE = 72;
const EDGE_SPEED = 0.012;

const tick = () => haptic.selection();

/** A peça na mão, na thread de UI: `from` é o lugar dela (-1 sem nenhuma) e `to`, onde cai. */
interface Drag { from: SharedValue<number>; to: SharedValue<number>; dy: SharedValue<number>; lift: SharedValue<number>; heights: SharedValue<Record<string, number>> }

/** As peças na ordem da pessoa. Segurar no título pega a peça e as outras abrem o lugar dela; o menu "Mover" faz o mesmo sem arrastar.
 * `header` rola junto, e `seen` diz se ainda está à vista. Sem `onMove` elas só se leem. */
export function PieceList({ pieces, header, onMove }: { pieces: readonly PieceContent[]; header: (seen: boolean) => ReactNode; onMove: ((id: string, to: number) => void) | null }) {
  const p = usePalette();
  const reduced = useReducedMotion();
  const scroll = useAnimatedRef<Animated.ScrollView>();
  const content = useRef<View>(null);
  const [dragging, setDragging] = useState(false);
  const [keyboard, setKeyboard] = useState(false);
  const [headSeen, setHeadSeen] = useState(true);
  const order = pieces.map((x) => x.id).join('|');
  const ids = useMemo(() => order.split('|'), [order]);
  const movable = !!onMove && pieces.length > 1;

  const from = useSharedValue(-1);
  const to = useSharedValue(-1);
  const dy = useSharedValue(0);
  const lift = useSharedValue(0);
  const heights = useSharedValue<Record<string, number>>({});
  const held = useSharedValue(false);
  const fingerY = useSharedValue(0);
  const fingerDy = useSharedValue(0);
  const offset = useSharedValue(0);
  const startOffset = useSharedValue(0);
  const viewTop = useSharedValue(0);
  const viewHeight = useSharedValue(0);
  const headHeight = useSharedValue(0);
  const contentHeight = useSharedValue(0);
  const drag = useMemo<Drag>(() => ({ from, to, dy, lift, heights }), [from, to, dy, lift, heights]);

  const follow = () => {
    'worklet';
    dy.value = fingerDy.value + offset.value - startOffset.value;
    const next = dropIndex(ids.map((id) => heights.value[id] ?? 0), from.value, dy.value);
    if (next === to.value) return;
    to.value = next;
    scheduleOnRN(tick);
  };
  const edge = useFrameCallback(({ timeSincePreviousFrame }) => {
    const at = fingerY.value - viewTop.value;
    const push = at < EDGE ? at - EDGE : Math.max(0, at - (viewHeight.value - EDGE));
    const next = Math.max(0, Math.min(contentHeight.value - viewHeight.value, offset.value + push * EDGE_SPEED * (timeSincePreviousFrame ?? 16)));
    if (!held.value || next === offset.value) return;
    offset.value = next;
    scrollTo(scroll, 0, next, false);
    follow();
  }, false);
  // A ordem nova já pôs cada peça no lugar para onde ela tinha andado: o deslocamento sai junto. A que chega de fora no meio do arraste encerra
  // ele inteiro: o resto do gesto fala de lugares que não existem mais, e a rolagem ficaria travada.
  useLayoutEffect(() => {
    held.value = false; from.value = -1; to.value = -1; dy.value = 0; lift.value = 0;
    edge.setActive(false);
    setDragging(false);
  }, [order, held, from, to, dy, lift, edge]);
  const onLift = useCallback(() => { haptic.light(); setDragging(true); edge.setActive(true); }, [edge]);
  const onRelease = useCallback(() => edge.setActive(false), [edge]);
  const moveRef = useRef(onMove);
  moveRef.current = onMove;
  const onDrop = useCallback((id: string, place: number | null) => {
    setDragging(false);
    if (place !== null) moveRef.current?.(id, place);
  }, []);
  useEffect(() => () => edge.setActive(false), [edge]);

  const gestures = useMemo(() => ids.map((id, index) => Gesture.Pan().enabled(movable && !keyboard).activateAfterLongPress(HOLD_MS)
    .onStart((e) => {
      'worklet';
      if (from.value >= 0) return;
      const box = measure(scroll);
      viewTop.value = box?.pageY ?? 0;
      startOffset.value = offset.value;
      fingerY.value = e.absoluteY;
      fingerDy.value = 0;
      dy.value = 0;
      to.value = index;
      from.value = index;
      held.value = true;
      lift.value = withTiming(1, { duration: reduced ? 0 : SHIFT_MS, easing: EASE_OUT });
      scheduleOnRN(onLift);
    })
    .onUpdate((e) => {
      'worklet';
      if (!held.value || from.value !== index) return;
      fingerY.value = e.absoluteY;
      fingerDy.value = e.translationY;
      follow();
    })
    .onFinalize((_e, success) => {
      'worklet';
      if (!held.value || from.value !== index) return;
      // As alturas podem ter mudado desde o último movimento do dedo.
      if (success) follow();
      held.value = false;
      const place = success ? to.value : index;
      const list = ids.map((x) => heights.value[x] ?? 0);
      to.value = place;
      scheduleOnRN(onRelease);
      lift.value = withTiming(0, { duration: reduced ? 0 : SHIFT_MS, easing: EASE_OUT });
      dy.value = withTiming(slotTop(list, index, place) - slotTop(list, index, index), { duration: reduced ? 0 : SHIFT_MS, easing: EASE_OUT }, (finished) => {
        if (!finished) return;
        if (place === index) from.value = -1;
        scheduleOnRN(onDrop, id, place === index ? null : place);
      });
    })), [ids, movable, keyboard, reduced, onLift, onRelease, onDrop]);

  const onScroll = useAnimatedScrollHandler((e) => { if (!held.value) offset.value = e.contentOffset.y; });
  useAnimatedReaction(() => !headHeight.value || offset.value < headHeight.value, (now, before) => { if (before !== null && now !== before) scheduleOnRN(setHeadSeen, now); });
  const zone = useAnimatedStyle(() => {
    if (from.value < 0) return { opacity: 0, height: 0, transform: [{ translateY: 0 }] };
    const list = ids.map((id) => heights.value[id] ?? 0);
    return { opacity: 1, height: list[from.value], transform: [{ translateY: slotTop(list, from.value, to.value) }] };
  }, [ids]);

  // O teclado encolhe a lista: o campo aberto dentro de uma peça sobe para a parte que sobrou.
  const reveal = useCallback((visible: number) => {
    const field = TextInput.State.currentlyFocusedInput();
    const list = content.current;
    if (!field || !list) return;
    field.measureLayout(list, (_x, y, _width, height) => {
      const hidden = y + height + PIECE_GAP - (offset.value + visible);
      if (hidden > 0) scroll.current?.scrollTo({ y: offset.value + hidden, animated: !reduced });
    }, () => { /* o campo de mensagem, que fica fora da lista */ });
  }, [offset, scroll, reduced]);
  useEffect(() => {
    const open = Keyboard.addListener('keyboardDidShow', () => { setKeyboard(true); reveal(viewHeight.value); });
    const closed = Keyboard.addListener('keyboardDidHide', () => setKeyboard(false));
    return () => { open.remove(); closed.remove(); };
  }, [reveal, viewHeight]);

  const moveTo = (piece: PieceContent, place: number) => {
    haptic.selection();
    onMove?.(piece.id, place);
    AccessibilityInfo.announceForAccessibility(m.assistant_board_moved({ piece: piece.title, place: place + 1, total: pieces.length }));
  };

  return <Animated.ScrollView ref={scroll} onScroll={onScroll} scrollEventThrottle={16} scrollEnabled={!dragging} style={styles.fill}
    keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" contentContainerStyle={styles.content}
    onLayout={(e) => { const { height } = e.nativeEvent.layout; viewHeight.value = height; if (keyboard) reveal(height); }}
    onContentSizeChange={(_width, height) => { contentHeight.value = height; }}>
    <View ref={content} collapsable={false}>
      <View onLayout={(e) => { headHeight.value = e.nativeEvent.layout.height; }}>{header(headSeen)}</View>
      <View style={styles.list}>
        <Animated.View pointerEvents="none" style={[styles.zone, { borderColor: p.accA(0.7) }, zone]} />
        {pieces.map((piece, index) => <Slot key={piece.id} id={piece.id} index={index} drag={drag} ids={ids} reduced={reduced}>
          <PieceCard piece={piece} gesture={gestures[index]} menu={movable ? <MoveMenu title={piece.title} index={index} last={pieces.length - 1} onMove={(place) => moveTo(piece, place)} /> : null} />
        </Slot>)}
      </View>
    </View>
  </Animated.ScrollView>;
}

/** O lugar de uma peça: na mão ela segue o dedo por cima das outras; fora dela, abre espaço para a que passa. */
function Slot({ id, index, drag, ids, reduced, children }: { id: string; index: number; drag: Drag; ids: readonly string[]; reduced: boolean; children: ReactNode }) {
  const style = useAnimatedStyle(() => {
    const from = drag.from.value;
    if (from === index) {
      const up = reduced ? 0 : drag.lift.value;
      return { zIndex: 2, transform: [{ translateX: 10 * up }, { translateY: drag.dy.value }, { scale: 1 + 0.03 * up }, { rotate: `${-0.8 * up}deg` }] };
    }
    const shift = from < 0 ? 0 : withTiming(pieceShift(ids.map((id) => drag.heights.value[id] ?? 0), index, from, drag.to.value), { duration: reduced ? 0 : SHIFT_MS, easing: EASE_OUT });
    return { zIndex: 1, transform: [{ translateX: 0 }, { translateY: shift }, { scale: 1 }, { rotate: '0deg' }] };
  }, [index, ids, reduced]);
  // Na thread de UI: duas medidas no mesmo quadro partiriam da mesma lista de antes.
  const measured = (height: number) => drag.heights.modify((all) => { 'worklet'; return { ...all, [id]: height }; });
  return <Animated.View style={style} onLayout={(e) => measured(e.nativeEvent.layout.height)}>{children}</Animated.View>;
}

function MoveMenu({ title, index, last, onMove }: { title: string; index: number; last: number; onMove: (to: number) => void }) {
  const p = usePalette();
  const actions = [...(index > 0 ? [{ id: 'up', title: m.assistant_board_move_up() }] : []), ...(index < last ? [{ id: 'down', title: m.assistant_board_move_down() }] : [])];
  const label = m.assistant_board_move_piece({ piece: title });
  return <MenuView title={label} actions={actions} onPressAction={({ nativeEvent }) => onMove(nativeEvent.event === 'up' ? index - 1 : index + 1)}>
    {/* Sem Pressable aqui dentro: ele roubaria o toque que abre o menu nativo. */}
    <View style={styles.menu} accessible accessibilityRole="button" accessibilityLabel={label}>
      <Icon name="Ellipsis" size={18} color={p.sub} />
    </View>
  </MenuView>;
}

const styles = StyleSheet.create((theme) => ({
  fill: { flex: 1 },
  content: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[4] },
  list: { gap: PIECE_GAP },
  zone: { position: 'absolute', top: 0, left: 0, right: 0, borderWidth: 2, borderStyle: 'dashed', borderRadius: theme.base.radius.lg },
  menu: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
}));
