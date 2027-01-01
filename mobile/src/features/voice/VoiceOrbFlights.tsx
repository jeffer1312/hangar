import { useEffect } from 'react';
import { View } from 'react-native';
import Animated, { Easing, useAnimatedProps, useAnimatedStyle, useSharedValue, withTiming, type SharedValue } from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import Svg, { Path } from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { misturar } from '../../theme/paleta';
import { DOCK_ORB, VoiceOrb } from './VoiceOrb';
import { orbColors } from './voiceOrbFrame';
import { BEAM_MS, landFlight, useVoiceOrb, type Point, type VoiceOrbBeam, type VoiceOrbFlight } from './voiceOrbStore';

const AnimatedPath = Animated.createAnimatedComponent(Path);
const glide = Easing.bezierFn(0.5, 0, 0.1, 1);
const dart = Easing.bezierFn(0.77, 0, 0.175, 1);
/** O tamanho da orbe dentro do botão. */
const BUTTON_ORB = 8;
const BIRTH_MS = 800;
const END_MS = 600;
const BIRTH_BOW = -90;
const END_BOW = -60;
/** O rastro ainda some depois de a luz chegar. */
const BEAM_TAIL = 1.5;
const TRAIL_MS = 187;
const PIECES = [0, 1, 2, 3, 4, 5, 6];

/** Curva com um desvio só, de `a` a `b` passando perto de `c`. */
function along(a: Point, b: Point, c: Point, t: number): Point {
  'worklet';
  const s = 1 - t;
  return { x: s * s * a.x + 2 * s * t * c.x + t * t * b.x, y: s * s * a.y + 2 * s * t * c.y + t * t * b.y };
}

type Path3 = { a: Point; b: Point; c: Point };

function Piece({ i, path, head, tail, stroke, width, opacity }: {
  i: number; path: Path3; head: SharedValue<number>; tail: SharedValue<number>; stroke: string; width: number; opacity: number;
}) {
  const { a, b, c } = path;
  const props = useAnimatedProps(() => {
    const span = head.value - tail.value;
    const p = along(a, b, c, tail.value + (span * i) / PIECES.length);
    const q = along(a, b, c, tail.value + (span * (i + 1)) / PIECES.length);
    return { d: `M${p.x.toFixed(1)} ${p.y.toFixed(1)}L${q.x.toFixed(1)} ${q.y.toFixed(1)}` };
  });
  return <AnimatedPath animatedProps={props} stroke={stroke} strokeWidth={width} strokeOpacity={opacity} strokeLinecap="round" fill="none" />;
}

/** O rastro de luz: fino e apagado atrás, cheio na frente. */
function Trail({ path, head, tail, width, opacity }: { path: Path3; head: SharedValue<number>; tail: SharedValue<number>; width: number; opacity: number }) {
  const { rt } = useUnistyles();
  const { low, high } = orbColors('blue', rt.themeName !== 'light');
  return <Svg style={StyleSheet.absoluteFillObject} pointerEvents="none">
    {PIECES.map((i) => {
      const f = (i + 1) / PIECES.length;
      return <Piece key={i} i={i} path={path} head={head} tail={tail} stroke={misturar(low, high, f)} width={width * (0.3 + 0.7 * f)} opacity={opacity * f * f} />;
    })}
  </Svg>;
}

/** A orbe entre o botão da voz e o lugar dela. */
function Flight({ flight, onEnd }: { flight: VoiceOrbFlight; onEnd: () => void }) {
  const { from, to, kind } = flight;
  const birth = kind === 'birth';
  const duration = birth ? BIRTH_MS : END_MS;
  const form = useVoiceOrb((s) => s.look?.form ?? 'idle');
  const path: Path3 = { a: from, b: to, c: { x: (from.x + to.x) / 2, y: (from.y + to.y) / 2 + 2 * (birth ? BIRTH_BOW : END_BOW) } };
  const { a, b, c } = path;
  const head = useSharedValue(0);
  const tail = useSharedValue(0);
  const clock = useSharedValue(0);
  useEffect(() => {
    head.value = withTiming(1, { duration, easing: glide });
    // O rastro repete o caminho um instante depois.
    tail.value = withTiming(1, { duration: duration + TRAIL_MS, easing: glide });
    clock.value = withTiming(1, { duration, easing: Easing.linear }, (finished) => { if (finished) scheduleOnRN(onEnd); });
  }, []);
  const style = useAnimatedStyle(() => {
    const p = along(a, b, c, head.value);
    const start = birth ? BUTTON_ORB / DOCK_ORB : 1;
    const stop = birth ? 1 : BUTTON_ORB / DOCK_ORB;
    return {
      opacity: birth ? Math.min(1, clock.value * 4) : Math.min(1, (1 - clock.value) * 4),
      transform: [{ translateX: p.x - DOCK_ORB }, { translateY: p.y - DOCK_ORB }, { scale: start + (stop - start) * head.value }],
    };
  });
  return <>
    <Trail path={path} head={head} tail={tail} width={DOCK_ORB} opacity={0.18} />
    <Animated.View style={[styles.free, style]}><VoiceOrb form={birth ? form : 'idle'} radius={DOCK_ORB} /></Animated.View>
  </>;
}

/** A luz que sai da orbe e vai até a linha da sessão. */
function Beam({ beam, onEnd }: { beam: VoiceOrbBeam; onEnd: () => void }) {
  const { from, to } = beam;
  const path: Path3 = { a: from, b: to, c: { x: (from.x + to.x) / 2, y: Math.min(from.y, to.y) - 20 } };
  const { a, b, c } = path;
  const u = useSharedValue(0);
  const head = useSharedValue(0);
  const tail = useSharedValue(0);
  useEffect(() => {
    head.value = withTiming(1, { duration: BEAM_MS, easing: dart });
    tail.value = withTiming(1, { duration: BEAM_MS * 1.42, easing: dart });
    u.value = withTiming(BEAM_TAIL, { duration: BEAM_MS * BEAM_TAIL, easing: Easing.linear }, (finished) => { if (finished) scheduleOnRN(onEnd); });
  }, []);
  const fade = useAnimatedStyle(() => ({ opacity: u.value <= 1 ? 1 : Math.max(0, 1 - (u.value - 1) / (BEAM_TAIL - 1)) }));
  const dot = useAnimatedStyle(() => {
    const p = along(a, b, c, head.value);
    return { opacity: u.value < 1.02 ? 1 : 0, transform: [{ translateX: p.x - DOT_R }, { translateY: p.y - DOT_R }] };
  });
  return <Animated.View style={[StyleSheet.absoluteFillObject, fade]}>
    <Trail path={path} head={head} tail={tail} width={9} opacity={0.1} />
    <Trail path={path} head={head} tail={tail} width={3.4} opacity={0.75} />
    <Animated.View style={[styles.free, styles.dot, dot]} />
  </Animated.View>;
}

/** Por cima de tudo e sem receber toque: o que viaja entre as peças da voz. */
export default function VoiceOrbFlights() {
  const flight = useVoiceOrb((s) => s.flight);
  const beam = useVoiceOrb((s) => s.beam);
  if (!flight && !beam) return null;
  return <View style={StyleSheet.absoluteFillObject} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {beam ? <Beam key={`beam-${beam.id}`} beam={beam} onEnd={() => useVoiceOrb.setState((s) => (s.beam?.id === beam.id ? { beam: null } : s))} /> : null}
    {flight ? <Flight key={`flight-${flight.id}`} flight={flight} onEnd={() => landFlight(flight.id)} /> : null}
  </View>;
}

const DOT_R = 3.4;
const styles = StyleSheet.create(() => ({
  free: { position: 'absolute', left: 0, top: 0 },
  dot: { width: DOT_R * 2, height: DOT_R * 2, borderRadius: DOT_R, backgroundColor: '#fff' },
}));
