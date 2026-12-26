import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, type ReactNode } from 'react';
import { useWindowDimensions, type LayoutChangeEvent } from 'react-native';
import { Gesture, GestureDetector } from 'react-native-gesture-handler';
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSpring } from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';

const SPRING = { duration: 320, dampingRatio: 1 } as const;
/** Faixa da borda esquerda de onde o arrasto volta para a lista. */
const EDGE = 36;
// Quanto a lista recua e escurece com o detalhe por cima.
const LIST_SHIFT = 26;
const LIST_DIM = 0.6;
// Soltou: vale onde o dedo chegaria com a velocidade dele, em segundos à frente.
const PROJECTION_S = 0.25;
const CLOSE_AT = 0.36;

/** O detalhe por cima da lista, que continua montada e guarda a rolagem. Entra pela direita e volta pelo cabeçalho ou
 *  pelo arrasto da borda; `onClosed` só chega com ele já fora da tela. Quem muda `open` para falso sem `hide` tira o
 *  detalhe na hora. `sliding` desligado: troca sem movimento. */
export function useDetailSlide({ open, sliding, onClosed }: { open: boolean; sliding: boolean; onClosed: () => void }) {
  const still = useReducedMotion() || !sliding;
  const screen = useWindowDimensions().width;
  const width = useSharedValue(screen);
  const x = useSharedValue(open ? 0 : screen);
  const shown = useRef(open);
  const closing = useRef(false);
  const closed = useRef(onClosed);
  useEffect(() => { closed.current = onClosed; }, [onClosed]);
  const onLayout = useCallback((e: LayoutChangeEvent) => {
    // `width.value` relido aqui ainda é a largura de antes.
    const measured = e.nativeEvent.layout.width;
    width.value = measured;
    // Fora da tela é a largura nova: com a antiga, girar o aparelho deixaria a lista recuada.
    if (!shown.current) x.value = measured;
  }, [width, x]);
  const finish = useCallback(() => { closing.current = false; shown.current = false; closed.current(); }, []);
  const release = useCallback(() => { closing.current = false; }, []);

  useLayoutEffect(() => {
    if (open === shown.current) return;
    closing.current = false;
    shown.current = open;
    x.value = open && still ? 0 : width.value;
    if (open && !still) x.value = withSpring(0, SPRING);
  }, [open, still, width, x]);
  const hide = useCallback((velocity = 0) => {
    if (closing.current) return;
    if (still) {
      x.value = width.value;
      finish();
      return;
    }
    closing.current = true;
    x.value = withSpring(width.value, { ...SPRING, velocity, overshootClamping: true }, (done) => {
      if (done) scheduleOnRN(finish);
    });
  }, [finish, still, width, x]);

  const pan = useMemo(() => Gesture.Pan()
    .hitSlop({ left: 0, width: EDGE })
    .activeOffsetX(10)
    .failOffsetY([-12, 12])
    .onStart(() => { scheduleOnRN(release); })
    .onUpdate((e) => { x.value = Math.max(0, e.translationX); })
    .onEnd((e, success) => {
      if (success && x.value + e.velocityX * PROJECTION_S > width.value * CLOSE_AT) scheduleOnRN(hide, e.velocityX);
      else x.value = still ? 0 : withSpring(0, { ...SPRING, velocity: e.velocityX });
    }), [hide, release, still, width, x]);

  const list = useAnimatedStyle(() => ({ transform: [{ translateX: sliding ? -LIST_SHIFT * (1 - Math.min(1, x.value / width.value)) : 0 }] }), [sliding]);
  const dim = useAnimatedStyle(() => ({ opacity: sliding ? LIST_DIM * (1 - Math.min(1, x.value / width.value)) : 0 }), [sliding]);
  const detail = useAnimatedStyle(() => ({ transform: [{ translateX: sliding ? x.value : 0 }] }), [sliding]);
  return { sliding, onLayout, hide, pan, list, dim, detail };
}

/** `swipe`: o arrasto da borda volta; desligado quando o voltar não leva à lista. */
export function DetailLayer({ slide, swipe, children }: { slide: ReturnType<typeof useDetailSlide>; swipe: boolean; children: ReactNode }) {
  const { theme } = useUnistyles();
  return (
    <>
      <Animated.View pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: theme.ink.scrim }, slide.dim]} />
      <GestureDetector gesture={slide.pan.enabled(slide.sliding && swipe)}>
        <Animated.View style={[StyleSheet.absoluteFill, slide.sliding && { backgroundColor: theme.tokens.bg.base }, slide.detail]}>{children}</Animated.View>
      </GestureDetector>
    </>
  );
}
