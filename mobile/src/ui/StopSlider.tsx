import { useEffect, useMemo, useRef, useState } from 'react';
import { Text, View } from 'react-native';
import { LinearGradient } from 'expo-linear-gradient';
import { Brain } from 'lucide-react-native';
import { Gesture, GestureDetector, GestureHandlerRootView } from 'react-native-gesture-handler';
import Animated, { Easing, FadeInDown, FadeInUp, interpolateColor, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withSequence, withSpring, withTiming, type SharedValue } from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { prefs } from '../stores/prefs';
import { haptic } from './haptics';
import { Icon } from './Icon';

export interface Stop { id: string; label: string }

const HEIGHT = 44;
const EDGE = HEIGHT / 2;
const THUMB = 42;
const BRAIN = 25;
const SWEEP = 90;
const EASE_OUT = Easing.bezier(0.23, 1, 0.32, 1);
const SETTLE = { duration: 380, dampingRatio: 0.75 };
const TOP = ['#a9b0ff', '#c79af0', '#f3ad7c'];
const SPARK_TOP = ['#ee9a63', '#f6cf7a', '#c79af0', '#a9b0ff', '#ffffff'];
const SPARK = ['#a9b0ff', '#ffffff', '#c9cdfa'];
const HINT_KEY = 'ui.stopSliderHinted';

/** A comemoração de cada força, da mais discreta à maior; `0` é a volta ao padrão. */
const EFFECTS = [
  { scale: 0.9, ms: 300, sparks: 0, reach: 0, ring: 0, sweep: 0 },
  { scale: 1.08, ms: 240, sparks: 1, reach: 22, ring: 0, sweep: 0 },
  { scale: 1.13, ms: 300, sparks: 3, reach: 26, ring: 1.45, sweep: 0 },
  { scale: 1.17, ms: 340, sparks: 5, reach: 30, ring: 1.65, sweep: 0.18 },
  { scale: 1.24, ms: 420, sparks: 9, reach: 36, ring: 1.9, sweep: 0.3 },
  { scale: 1.32, ms: 620, sparks: 18, reach: 42, ring: 2.5, sweep: 0.55 },
];

/** A força (0 a 5) de uma parada: a última é sempre a maior, qualquer que seja o número de níveis do modelo. */
export function stopStrength(index: number, count: number, unset: boolean): number {
  const levels = unset ? count - 1 : count;
  const level = unset ? index : index + 1;
  if (level <= 0 || levels <= 0) return 0;
  return level >= levels ? 5 : Math.min(4, Math.max(1, Math.round((level / levels) * 5)));
}

// O empurrãozinho que mostra que dá para arrastar para de aparecer depois do primeiro uso.
function hintDone(): boolean { try { return prefs.getBoolean(HINT_KEY) === true; } catch { return true; } }
function finishHint() { try { if (!hintDone()) prefs.set(HINT_KEY, true); } catch { /* sem disco, o empurrãozinho só se repete */ } }

function mix(a: string, b: string, t: number): string {
  const at = (hex: string, i: number) => parseInt(hex.slice(1 + i * 2, 3 + i * 2), 16);
  return `rgb(${[0, 1, 2].map((i) => Math.round(at(a, i) + (at(b, i) - at(a, i)) * t)).join(',')})`;
}
const topColor = (t: number) => (t < 0.5 ? mix(TOP[0], TOP[1], t * 2) : mix(TOP[1], TOP[2], t * 2 - 1));

/** Barra com um ponto em cada parada. O valor só sobe ao soltar; `onMove` avisa cada parada no caminho. */
export function StopSlider({ label, stops, index, onChange, onMove, disabled = false, unset = false, brain = false }: {
  label: string; stops: Stop[]; /** `-1`: valor desconhecido. */ index: number;
  onChange: (index: number) => unknown; onMove?: (index: number) => void; disabled?: boolean;
  /** A primeira parada é "sem escolha": a barra fica vazia nela. */
  unset?: boolean;
  /** O cérebro que enche na bolinha e a comemoração de cada nível. */
  brain?: boolean;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [moving, setMoving] = useState<number | null>(null);
  const [burst, setBurst] = useState<{ key: number; strength: number; at: number } | null>(null);
  const turn = useRef(0);
  const played = useRef(-1);
  const last = stops.length - 1;
  const shown = moving ?? index;
  const place = Math.max(0, shown);
  const empty = shown < 0 || (unset && shown === 0);
  const strength = shown < 0 ? 0 : stopStrength(shown, stops.length, unset);
  const top = brain && strength === 5;

  const width = useSharedValue(0);
  const x = useSharedValue(EDGE);
  const held = useSharedValue(false);
  const hover = useSharedValue(place);
  const grip = useSharedValue(1);
  const pop = useSharedValue(1);
  const tilt = useSharedValue(0);
  const nudge = useSharedValue(0);
  const pull = useSharedValue(0);
  const sweep = useSharedValue(0);
  const shine = useSharedValue(0);
  const fill = useSharedValue(strength / 5);

  const centerOf = (i: number, w: number) => { 'worklet'; return EDGE + (last > 0 ? ((w - HEIGHT) * i) / last : 0); };

  useEffect(() => {
    if (held.value || !width.value) return;
    const to = centerOf(place, width.value);
    x.value = reduced ? to : withSpring(to, SETTLE);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [place, last, reduced]);
  useEffect(() => { fill.value = reduced ? strength / 5 : withTiming(strength / 5, { duration: 260, easing: EASE_OUT }); }, [fill, strength, reduced]);
  useEffect(() => {
    if (!brain || reduced || disabled || hintDone()) return;
    const step = () => withSequence(withTiming(13, { duration: 260, easing: EASE_OUT }), withSpring(0, SETTLE));
    nudge.value = withDelay(550, withSequence(step(), withDelay(200, step())));
    // Só ao aparecer.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const celebrate = (i: number) => {
    if (!brain || reduced || played.current === i) return;
    played.current = i;
    const power = stopStrength(i, stops.length, unset);
    const fx = EFFECTS[power];
    pop.value = power === 5
      ? withSequence(withTiming(fx.scale, { duration: 136 }), withTiming(0.95, { duration: 143 }), withTiming(1.08, { duration: 143 }), withTiming(1, { duration: 198 }))
      : withSequence(withTiming(fx.scale, { duration: fx.ms * 0.35 }), withTiming(1, { duration: fx.ms * 0.65 }));
    if (power === 5) { tilt.value = withSequence(withTiming(-9, { duration: 136 }), withTiming(7, { duration: 143 }), withTiming(-3, { duration: 143 }), withTiming(0, { duration: 198 })); haptic.light(); }
    if (fx.sweep) { shine.value = fx.sweep; sweep.value = 0; sweep.value = withTiming(1, { duration: power === 5 ? 620 : 480, easing: EASE_OUT }); }
    if (fx.sparks) setBurst({ key: ++turn.current, strength: power, at: centerOf(i, width.value) });
  };
  const step = (i: number) => {
    finishHint();
    haptic.selection();
    setMoving(i);
    onMove?.(i);
    played.current = -1;
    // O fim da barra comemora na chegada; os outros, ao soltar, para o arraste não espalhar faísca no caminho.
    if (i === last) celebrate(i);
  };
  const seq = useRef(0);
  const commit = (i: number) => {
    const mine = ++seq.current;
    const settle = () => { if (mine === seq.current) setMoving(null); };
    if (i === index) { settle(); return; }
    setMoving(i);
    celebrate(i);
    // A escolha pode demorar a valer: a bolinha espera no lugar e volta se ela falhar.
    void Promise.resolve(onChange(i)).then(settle, settle);
  };
  // Gesto cancelado (a tela rolou, outra janela entrou) não escolhe nada.
  const cancel = () => { setMoving(null); onMove?.(index); };
  const choose = (i: number) => { const to = Math.max(0, Math.min(last, i)); if (to === shown) return; step(to); commit(to); };

  const nearest = (at: number) => {
    'worklet';
    const w = width.value;
    return last > 0 && w ? Math.round(((Math.max(EDGE, Math.min(w - EDGE, at)) - EDGE) / (w - HEIGHT)) * last) : 0;
  };
  const follow = (at: number) => {
    'worklet';
    const w = width.value;
    if (!w) return;
    const over = at < 0 ? at : at > w ? at - w : 0;
    pull.value = Math.sign(over) * Math.min(9, Math.sqrt(Math.abs(over)) * 1.3);
    x.value = Math.max(EDGE, Math.min(w - EDGE, at));
    const i = nearest(at);
    if (i === hover.value) return;
    hover.value = i;
    scheduleOnRN(step, i);
  };
  const rest = Math.max(0, index);
  // Só o movimento de lado é da barra: o de cima para baixo é da tela que rola em volta dela.
  const pan = Gesture.Pan().enabled(!disabled && last > 0).activeOffsetX([-5, 5]).failOffsetY([-12, 12])
    .onBegin(() => { nudge.value = 0; grip.value = withTiming(1.1, { duration: 140 }); })
    .onStart((e) => { held.value = true; hover.value = place; follow(e.x); })
    .onUpdate((e) => follow(e.x))
    .onFinalize((_e, done) => {
      grip.value = withTiming(1, { duration: 160 });
      if (!held.value) return;
      held.value = false;
      pull.value = withSpring(0, SETTLE);
      x.value = withSpring(centerOf(done ? hover.value : rest, width.value), SETTLE);
      if (done) scheduleOnRN(commit, hover.value); else scheduleOnRN(cancel);
    });
  const tap = Gesture.Tap().enabled(!disabled && last > 0)
    .onEnd((e, done) => { if (done) scheduleOnRN(choose, nearest(e.x)); });
  const gesture = Gesture.Race(pan, tap);

  const trackStyle = useAnimatedStyle(() => ({ transformOrigin: pull.value < 0 ? 'right' : 'left', transform: [{ scaleX: 1 + (width.value ? Math.abs(pull.value) / width.value : 0) }] }));
  const fillStyle = useAnimatedStyle(() => ({ transform: [{ translateX: x.value + EDGE - width.value }] }));
  const thumbStyle = useAnimatedStyle(() => ({ transform: [{ translateX: x.value - THUMB / 2 + nudge.value }, { scale: grip.value * pop.value }, { rotate: `${tilt.value}deg` }] }));
  const dotStyle = useAnimatedStyle(() => ({ transform: [{ scale: 1 + (grip.value - 1) * 3.5 }] }));
  const sweepStyle = useAnimatedStyle(() => ({ opacity: sweep.value > 0 && sweep.value < 1 ? shine.value : 0, transform: [{ translateX: -SWEEP + sweep.value * (width.value + SWEEP) }] }));

  const text = shown < 0 ? '—' : stops[shown]?.label ?? '—';
  // O nome novo entra do lado para onde a bolinha foi: de baixo ao subir, de cima ao descer.
  const before = useRef(place);
  const Enter = place >= before.current ? FadeInDown : FadeInUp;
  useEffect(() => { before.current = place; }, [place]);
  return <View style={disabled && moving === null && styles.off}>
    <View style={styles.head}>
      <Text style={styles.label}>{label}</Text>
      <Animated.Text key={text} entering={reduced ? undefined : Enter.duration(190).easing(EASE_OUT).withInitialValues({ transform: [{ translateY: Enter === FadeInDown ? 9 : -9 }] })} style={styles.value} numberOfLines={1}>
        {top ? [...text].map((letter, i) => <Text key={i} style={{ color: topColor(text.length > 1 ? i / (text.length - 1) : 0) }}>{letter}</Text>) : text}
      </Animated.Text>
    </View>
    {/* A folha nativa fica fora da raiz de gestos do app. */}
    <GestureHandlerRootView style={styles.root}>
      <GestureDetector gesture={gesture}>
        <Animated.View style={[styles.bar, trackStyle]} accessible accessibilityRole="adjustable" accessibilityLabel={label}
          accessibilityValue={{ text }} accessibilityState={{ disabled }}
          accessibilityActions={[{ name: 'increment' }, { name: 'decrement' }]}
          onAccessibilityAction={disabled ? undefined : (e) => choose(shown + (e.nativeEvent.actionName === 'increment' ? 1 : -1))}
          onLayout={(e) => { width.value = e.nativeEvent.layout.width; if (!held.value) x.value = centerOf(place, width.value); }}>
          <View style={styles.track} pointerEvents="none">
            <Animated.View style={[styles.fill, fillStyle, { backgroundColor: theme.tokens.accent.press, opacity: empty ? 0 : 0.55 + Math.max(strength, 1) * 0.09 }]}>
              {top ? <LinearGradient colors={[theme.tokens.accent.press, theme.tokens.accent.base, '#a873dc', '#ee9a63']} locations={[0, 0.45, 0.75, 1]}
                start={{ x: 0, y: 0 }} end={{ x: 1, y: 0 }} style={styles.cover} /> : null}
            </Animated.View>
            <View style={styles.dots}>{stops.map((stop, i) => <Animated.View key={stop.id} style={[styles.dot,
              { backgroundColor: !empty && i <= place ? theme.ink.onAccent : theme.tokens.text.muted }, dotStyle]} />)}</View>
            {brain ? <Animated.View style={[styles.sweep, sweepStyle]}>
              <LinearGradient colors={['rgba(255,255,255,0)', '#ffffff', 'rgba(255,255,255,0)']} start={{ x: 0, y: 0 }} end={{ x: 1, y: 0 }} style={styles.cover} />
            </Animated.View> : null}
          </View>
          {burst ? <Burst key={burst.key} strength={burst.strength} at={burst.at} onDone={() => setBurst((cur) => (cur?.key === burst.key ? null : cur))} /> : null}
          <Animated.View pointerEvents="none" style={[styles.thumb, !brain && styles.small, thumbStyle]}>
            {brain ? <FillingBrain fill={fill} calm={empty} /> : <>
              <View style={place === 0 && styles.end}><Icon name="ChevronLeft" size={14} color="#4c4a50" /></View>
              <View style={place === last && styles.end}><Icon name="ChevronRight" size={14} color="#4c4a50" /></View>
            </>}
          </Animated.View>
        </Animated.View>
      </GestureDetector>
    </GestureHandlerRootView>
  </View>;
}

/** O desenho cheio sobe por uma janela que se abre de baixo para cima. */
function FillingBrain({ fill, calm }: { fill: SharedValue<number>; calm: boolean }) {
  const { theme } = useUnistyles();
  const windowStyle = useAnimatedStyle(() => ({ transform: [{ translateY: BRAIN * (1 - fill.value * 0.96) }] }));
  const drawingStyle = useAnimatedStyle(() => ({ transform: [{ translateY: -BRAIN * (1 - fill.value * 0.96) }] }));
  return <View style={styles.brain}>
    <View style={styles.cover}><Animated.View style={[styles.window, windowStyle]}><Animated.View style={drawingStyle}>
      <Brain size={BRAIN} color={TOP[0]} fill={TOP[0]} strokeWidth={1.7} />
      <View style={styles.core} />
    </Animated.View></Animated.View></View>
    <Brain size={BRAIN} color={calm ? '#9a96a0' : theme.tokens.accent.press} strokeWidth={1.7} />
  </View>;
}

interface Spark { dx: number; dy: number; size: number; color: string }

function Burst({ strength, at, onDone }: { strength: number; at: number; onDone: () => void }) {
  const fx = EFFECTS[strength];
  const top = strength === 5;
  const p = useSharedValue(0);
  const ring = useSharedValue(0);
  const sparks = useMemo(() => Array.from({ length: fx.sparks }, (_, i): Spark => {
    // Para cima; no fim da barra, mais para a esquerda, onde há espaço.
    const angle = fx.sparks === 1 ? Math.PI * 1.35 : Math.PI * (1.04 + (top ? 0.62 : 0.88) * ((i + Math.random() * 0.6) / fx.sparks));
    const reach = fx.reach + Math.random() * (top ? 42 : 10);
    const colors = top ? SPARK_TOP : SPARK;
    return { dx: Math.cos(angle) * reach, dy: Math.sin(angle) * reach, size: (top ? 4 : 3) + Math.random() * 2.5, color: colors[i % colors.length] };
  }), [fx, top]);
  useEffect(() => {
    ring.value = withTiming(1, { duration: top ? 700 : 460, easing: EASE_OUT });
    if (top) second.value = withDelay(130, withTiming(1, { duration: 700, easing: EASE_OUT }));
    p.value = withTiming(1, { duration: top ? 900 : 580, easing: Easing.out(Easing.quad) }, (done) => { if (done) scheduleOnRN(onDone); });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const second = useSharedValue(0);
  const [from, to] = top ? ['#ee9a63', '#a873dc'] : ['#8f98f0', '#8f98f0'];
  const ringStyle = useAnimatedStyle(() => ({ opacity: 0.6 * (1 - ring.value), borderColor: interpolateColor(ring.value, [0, 1], [from, to]), transform: [{ scale: 1 + (fx.ring - 1) * ring.value }] }));
  const secondStyle = useAnimatedStyle(() => ({ opacity: second.value > 0 ? 0.6 * (1 - second.value) : 0, borderColor: interpolateColor(second.value, [0, 1], [from, to]), transform: [{ scale: 1 + (fx.ring - 1) * second.value }] }));
  return <View pointerEvents="none" style={[styles.burst, { left: at }]}>
    {fx.ring ? <Animated.View style={[styles.ring, ringStyle]} /> : null}
    {top ? <Animated.View style={[styles.ring, secondStyle]} /> : null}
    {sparks.map((spark, i) => <SparkDot key={i} spark={spark} p={p} fall={top ? 30 : 10} />)}
  </View>;
}

function SparkDot({ spark, p, fall }: { spark: Spark; p: SharedValue<number>; fall: number }) {
  const style = useAnimatedStyle(() => {
    const out = Math.min(1, p.value / 0.55);
    const drop = Math.max(0, (p.value - 0.55) / 0.45);
    return { opacity: 1 - drop, transform: [{ translateX: spark.dx * out }, { translateY: spark.dy * out + fall * drop * drop }, { scale: 1 - drop * 0.7 }] };
  });
  return <Animated.View style={[styles.spark, { width: spark.size, height: spark.size, marginLeft: -spark.size / 2, marginTop: -spark.size / 2, backgroundColor: spark.color }, style]} />;
}

const styles = StyleSheet.create((theme) => ({
  off: { opacity: 0.5 },
  head: { minHeight: 29, flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2], paddingHorizontal: theme.base.space[1], paddingBottom: theme.base.space[1.5] },
  label: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  value: { flexShrink: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  root: { height: HEIGHT },
  bar: { height: HEIGHT },
  track: { position: 'absolute', left: 0, right: 0, top: 0, bottom: 0, overflow: 'hidden', borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.border.default },
  fill: { position: 'absolute', left: 0, right: 0, top: 0, bottom: 0, overflow: 'hidden', borderRadius: theme.base.radius.full },
  cover: { position: 'absolute', left: 0, right: 0, top: 0, bottom: 0 },
  dots: { position: 'absolute', left: EDGE, right: EDGE, top: 0, bottom: 0, flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between' },
  dot: { width: 7, height: 7, marginHorizontal: -3.5, borderRadius: theme.base.radius.full },
  sweep: { position: 'absolute', left: 0, top: 0, bottom: 0, width: SWEEP },
  thumb: { position: 'absolute', left: 0, top: 1, width: THUMB, height: THUMB, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.full,
    backgroundColor: '#ffffff', shadowColor: '#000000', shadowOpacity: 0.4, shadowRadius: 5, shadowOffset: { width: 0, height: 2 }, elevation: 4 },
  small: { left: 2, top: 3, width: 38, height: 38 },
  end: { opacity: 0.2 },
  brain: { width: BRAIN, height: BRAIN },
  core: { position: 'absolute', left: BRAIN / 4, top: BRAIN / 4, width: BRAIN / 2, height: BRAIN / 2, backgroundColor: TOP[0] },
  window: { height: BRAIN, overflow: 'hidden' },
  burst: { position: 'absolute', top: EDGE, width: 0, height: 0 },
  ring: { position: 'absolute', left: -THUMB / 2, top: -THUMB / 2, width: THUMB, height: THUMB, borderWidth: 2, borderRadius: theme.base.radius.full },
  spark: { position: 'absolute', left: 0, top: 0, borderRadius: theme.base.radius.full },
}));
