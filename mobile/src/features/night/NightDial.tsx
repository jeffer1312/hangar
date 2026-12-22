import { useEffect, useRef, useState } from 'react';
import { Text, View } from 'react-native';
import { Gesture, GestureDetector } from 'react-native-gesture-handler';
import Animated, { Easing, useAnimatedProps, useAnimatedReaction, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import Svg, { Circle, G, Path, Text as SvgText } from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { NIGHT_STEP_MIN, nightDuration } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../../ui/haptics';
import { useSettingsColors } from '../config/colors';
import { DAY_MIN, DIAL_BOX, DIAL_CENTER, DIAL_RADIUS, dialPoint, dialSpan, minutesAhead, turnArc } from './dial';

const AnimatedPath = Animated.createAnimatedComponent(Path);
const AnimatedCircle = Animated.createAnimatedComponent(Circle);

const ENTRY_MS = 600;
/** Toque dentro do miolo não é da ponta: só o anel arrasta. */
const GRAB_RADIUS = 58;
const MOON = 'M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z';
const HOURS = [{ text: '0h', x: 0, y: -52 }, { text: '6h', x: 52, y: 0 }, { text: '12h', x: 0, y: 52 }, { text: '18h', x: -52, y: 0 }];
const TICKS = Array.from({ length: 48 }, (_, i) => {
  const outer = dialPoint(i / 48, DIAL_CENTER, 70);
  const inner = dialPoint(i / 48, DIAL_CENTER, i % 4 ? 67 : 65);
  return `M${outer.x} ${outer.y}L${inner.x} ${inner.y}`;
}).join('');

type Props = {
  size: number;
  /** Minutos do dia: agora, o começo da noite (com o modo desligado, é agora) e o fim; `null` = fim desconhecido. */
  now: number; start: number; end: number | null;
  on: boolean;
  /** O que falta, em segundos; aparece no miolo. */
  seconds: number | null;
  /** A cada passo do arraste e, ao soltar, a escolha. Sem eles o mostrador só mostra. */
  onStep?: (minute: number) => void;
  onCommit?: () => void;
  onDragging?: (dragging: boolean) => void;
  /** Ajuste pelo leitor de tela, em minutos. */
  onAdjust?: (delta: number) => void;
  valueText?: string;
  /** Só leitura: a ponta anda até o novo fim neste tempo, com o miolo contando junto. */
  glideMs?: number;
};

/** Mostrador de 24 h: meia-noite em cima, o arco vai do começo ao fim, a ponta do fim se arrasta de 5 em 5 minutos. */
export function NightDial({ size, now, start, end, on, seconds, onStep, onCommit, onDragging, onAdjust, valueText, glideMs }: Props) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const span = end === null ? 0 : minutesAhead(now, end);
  // Tudo que o arraste move mora na thread de UI; as contas de volta só reposicionam.
  const base = useSharedValue(now);
  const lead = useSharedValue(minutesAhead(start, now));
  const ahead = useSharedValue(span);
  const grow = useSharedValue(reduced ? 1 : 0);
  const grabbed = useSharedValue(false);
  const picked = useSharedValue(-1);
  const dragging = useRef(false);
  const [gliding, setGliding] = useState<number | null>(null);

  useEffect(() => { grow.value = withTiming(1, { duration: reduced ? 0 : ENTRY_MS, easing: Easing.out(Easing.cubic) }); }, [grow, reduced]);
  useEffect(() => { base.value = now; lead.value = minutesAhead(start, now); }, [base, lead, now, start]);
  useEffect(() => {
    if (dragging.current) return;
    ahead.value = glideMs && !reduced ? withTiming(span, { duration: glideMs, easing: Easing.inOut(Easing.cubic) }) : span;
  }, [ahead, span, glideMs, reduced]);
  const glides = !!glideMs && !reduced;
  useAnimatedReaction(() => (glides ? Math.round(ahead.value / NIGHT_STEP_MIN) * NIGHT_STEP_MIN : -1), (minutes, before) => {
    if (minutes >= 0 && minutes !== before) scheduleOnRN(setGliding, minutes);
  }, [glides]);

  const full = useAnimatedProps(() => ({
    d: turnArc((base.value - lead.value) / DAY_MIN, ((lead.value + ahead.value) / DAY_MIN) * grow.value, DIAL_CENTER, DIAL_RADIUS) }));
  const left = useAnimatedProps(() => ({ d: turnArc(base.value / DAY_MIN, (ahead.value / DAY_MIN) * grow.value, DIAL_CENTER, DIAL_RADIUS) }));
  const tip = useAnimatedProps(() => {
    const at = dialPoint((base.value - lead.value + (lead.value + ahead.value) * grow.value) / DAY_MIN, DIAL_CENTER, DIAL_RADIUS);
    return { cx: at.x, cy: at.y };
  });

  const step = (minutes: number) => { haptic.selection(); onStep?.((now + minutes) % DAY_MIN); };
  const hold = (held: boolean) => {
    dragging.current = held;
    onDragging?.(held);
    if (!held) onCommit?.();
  };
  const scale = DIAL_BOX / size;
  const follow = (x: number, y: number) => {
    'worklet';
    const minutes = dialSpan(x * scale - DIAL_CENTER, y * scale - DIAL_CENTER, base.value);
    if (minutes === picked.value) return;
    picked.value = minutes;
    ahead.value = minutes;
    scheduleOnRN(step, minutes);
  };
  const pan = Gesture.Pan().enabled(!!onStep && end !== null).minDistance(0)
    .onBegin((e) => {
      grabbed.value = Math.hypot(e.x * scale - DIAL_CENTER, e.y * scale - DIAL_CENTER) >= GRAB_RADIUS;
      if (!grabbed.value) return;
      picked.value = ahead.value;
      scheduleOnRN(hold, true);
      follow(e.x, e.y);
    })
    .onUpdate((e) => { if (grabbed.value) follow(e.x, e.y); })
    .onFinalize(() => {
      if (!grabbed.value) return;
      grabbed.value = false;
      scheduleOnRN(hold, false);
    });

  const start24 = dialPoint(start / DAY_MIN, DIAL_CENTER, DIAL_RADIUS);
  const duration = glides && gliding !== null ? nightDuration(gliding * 60) : seconds === null ? '—' : nightDuration(seconds);
  // "faltam 3 h 46": a palavra vai em cima ou embaixo do número, conforme o idioma.
  const [above, below] = on && seconds !== null ? m.night_left({ time: '|' }).split('|').map((part) => part.trim()) : ['', ''];
  const adjustable = !!onAdjust && end !== null;
  const face = (
    <View style={[styles.box, { width: size, height: size }]} accessible accessibilityRole={adjustable ? 'adjustable' : 'image'}
      accessibilityLabel={m.night_dial_label()} accessibilityValue={{ text: valueText ?? duration }}
      accessibilityActions={adjustable ? [{ name: 'increment' }, { name: 'decrement' }] : undefined}
      onAccessibilityAction={adjustable ? (e) => onAdjust?.(e.nativeEvent.actionName === 'increment' ? NIGHT_STEP_MIN : -NIGHT_STEP_MIN) : undefined}>
      <Svg width={size} height={size} viewBox={`0 0 ${DIAL_BOX} ${DIAL_BOX}`}>
        <Circle cx={DIAL_CENTER} cy={DIAL_CENTER} r={DIAL_RADIUS} fill="none" stroke={c.border} strokeWidth={30} />
        {end !== null ? <AnimatedPath animatedProps={full} fill="none" stroke={c.accent} strokeOpacity={on ? 0.3 : 1} strokeWidth={26} strokeLinecap="round" /> : null}
        {on && end !== null ? <AnimatedPath animatedProps={left} fill="none" stroke={c.accent} strokeWidth={26} strokeLinecap="round" /> : null}
        <Circle cx={DIAL_CENTER} cy={DIAL_CENTER} r={74} fill={theme.tokens.bg.base} />
        <Path d={TICKS} stroke={c.borderStrong} strokeWidth={1.2} strokeLinecap="round" />
        {HOURS.map((hour) => (
          <SvgText key={hour.text} x={DIAL_CENTER + hour.x} y={DIAL_CENTER + hour.y + 4.5} fill={c.faint} fontSize="12.5" textAnchor="middle">{hour.text}</SvgText>
        ))}
        {on ? null : <G transform={`translate(${start24.x - 7} ${start24.y - 7}) scale(0.58)`}><Path d={MOON} fill={theme.ink.onAccent} /></G>}
        {end !== null ? <AnimatedCircle animatedProps={tip} r={5} fill={theme.ink.onAccent} /> : null}
      </Svg>
      <View style={styles.center} pointerEvents="none">
        {above ? <Text style={[styles.word, { color: c.muted }]} maxFontSizeMultiplier={FONT_CAP}>{above}</Text> : null}
        <Text style={[styles.duration, { color: c.text }]} maxFontSizeMultiplier={FONT_CAP}>{duration}</Text>
        {below ? <Text style={[styles.word, { color: c.muted }]} maxFontSizeMultiplier={FONT_CAP}>{below}</Text> : null}
      </View>
    </View>
  );
  // Só leitura não pede a raiz de gestos: a folha das novidades não tem uma.
  return onCommit ? <GestureDetector gesture={pan}>{face}</GestureDetector> : face;
}

// O miolo não cresce com a fonte: sem teto, o texto passava por cima das horas.
const FONT_CAP = 1.2;
const styles = StyleSheet.create((theme) => ({
  box: { alignSelf: 'center' },
  center: { ...StyleSheet.absoluteFillObject, alignItems: 'center', justifyContent: 'center' },
  word: { fontSize: theme.base.text.xxxs },
  duration: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] },
}));
