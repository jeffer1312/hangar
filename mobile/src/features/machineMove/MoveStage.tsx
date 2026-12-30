import { memo, useEffect } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { cancelAnimation, Easing, useAnimatedProps, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withTiming, type SharedValue } from 'react-native-reanimated';
import Svg from 'react-native-svg';
import { LinearGradient } from 'expo-linear-gradient';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { misturar } from '../../theme/paleta';
import { Icon, type IconName } from '../../ui/Icon';
import { ProviderGlyph, hasProviderMark, providerColor } from '../../ui/ProviderGlyph';
import { useSettingsColors, withAlpha } from '../config/colors';
import {
  AnimatedPath, DASH, IN_OUT, OUT, Reveal, SETTLE, WHOLE, bump, circle, clamp, lengthOf, mix, pathOf, pointAt, useAccentRamp, usePulse, useTo, type Curve, type Point,
} from '../mainMachine/Stage';

// Tempos, curvas e medidas do mock aprovado: a sessão sai desta máquina, corre a linha e pousa na outra.

export const MOVE_STAGE_HEIGHT = 226;
const BIG = 62;
const SMALL = 44;
const ORB = 36;
/** Quantas esferas cabem em volta de uma máquina; a última vira a conta do resto. */
const ORBS = 5;
/** O verde-água dos arquivos fora do git, igual ao do computador. */
export const FILES_COLOR = '#7ed0c0';
const FILES_INK = '#0c2b26';
const SPHERE = '#f3eff0';

export interface MovePlace { id: string; name: string; icon: IconName; line: string; label: string; usable: boolean }
/** A esfera de uma sessão. `slot`: o lugar dela em volta da máquina; `from`: de onde ela veio voando; `part`: quanto do caminho já andou. */
export interface MoveOrb { name: string; provider: string; slot: number; from: Point | null; part: number; sending: boolean }
export interface MoveFlight { key: number; from: Point }

export function moveShape(width: number): { here: Point; there: Point; line: Curve } {
  const here = { x: width * 0.2, y: 104 }, there = { x: width * 0.79, y: 70 };
  const from = here.x + 42, to = there.x - 42;
  const bend = Math.min((to - from) * 0.34, 74);
  return { here, there, line: [{ x: from, y: here.y }, { x: from + bend, y: here.y - 6 }, { x: to - bend, y: there.y - 34 }, { x: to, y: there.y }] };
}

/** Onde a máquina `index` das `count` de baixo fica, e a largura do nome dela. */
export function moveBelow(width: number, count: number, index: number): { at: Point; room: number } {
  if (count === 1) return { at: { x: width * 0.79, y: 164 }, room: Math.min(150, width * 0.4) };
  const start = width * 0.2 + 40;
  const room = (width - 14 - start) / count;
  return { at: { x: start + room * (index + 0.5), y: 164 }, room: room - 6 };
}

/** O lugar da esfera `slot` de `count` em volta da máquina. */
export function moveFan(slot: number, count: number): Point {
  if (count <= 1) return { x: 0, y: -46 };
  if (count <= 3) return [{ x: -27, y: -37 }, { x: 0, y: -46 }, { x: 27, y: -37 }][count === 2 ? slot * 2 : slot];
  const part = slot / (count - 1);
  return { x: mix(-38, 38, part), y: -33 - 14 * Math.sin(Math.PI * part) };
}

const plus = (a: Point, b: Point): Point => ({ x: a.x + b.x, y: a.y + b.y });

const EDGE = 0.06;
/** De `rest` pela linha até `end`: a ponta de cada lado sai e entra no lugar da esfera. */
export function moveAlong(line: Curve, rest: Point, end: Point, travel: number): Point {
  'worklet';
  if (travel <= 0) return rest;
  if (travel < EDGE) { const t = travel / EDGE; return { x: mix(rest.x, line[0].x, t), y: mix(rest.y, line[0].y, t) }; }
  if (travel > 1 - EDGE) { const t = (travel - 1 + EDGE) / EDGE; return { x: mix(line[3].x, end.x, t), y: mix(line[3].y, end.y, t) }; }
  return pointAt(line, (travel - EDGE) / (1 - 2 * EDGE));
}

/** O palco. `slots`: quantas sessões o grupo tem, para o lugar de cada uma não mudar; `onPick` ausente: a escolha já foi feita. */
export const MoveStage = memo(function MoveStage({ here, there, others, route, orbs, slots, files, flight, going, done, width, clock, onPick }: {
  here: MovePlace; there: MovePlace; others: readonly MovePlace[]; route: string | null; orbs: readonly MoveOrb[]; slots: number; files: number; flight: MoveFlight | null;
  going: boolean; done: boolean; width: number; clock: SharedValue<number>; onPick?: (id: string) => void;
}) {
  const still = useReducedMotion();
  const c = useSettingsColors();
  const { here: a, there: b, line } = moveShape(width);
  const middle = pointAt(line, 0.5);
  const count = Math.min(slots, ORBS);
  const shown = orbs.filter((orb) => orb.slot < ORBS - 1);
  const folded = orbs.filter((orb) => orb.slot >= ORBS - 1);
  const landed = orbs.filter((orb) => orb.part >= 1).length;
  return <View style={[styles.stage, { width }]}>
    <Svg width={width} height={MOVE_STAGE_HEIGHT} style={styles.layer} fill="none" strokeLinecap="round" pointerEvents="none">
      {others.length ? <Branch line={line} to={moveBelow(width, others.length, 0).at} on={!going} /> : null}
      <Wire line={line} usable={there.usable} done={done} clock={clock} />
      {still ? null : <Landing at={b} count={landed} done={done} />}
    </Svg>
    {others.map((place, index) => { const { at, room } = moveBelow(width, others.length, index);
      return <Machine key={place.id} place={place} at={at} size={SMALL} room={room} shade={going ? 0 : place.usable ? 0.9 : 0.5} delay={540 + index * 50} role="other"
        onPress={onPick && place.usable ? () => onPick(place.id) : undefined} />; })}
    <Machine place={here} at={a} size={BIG} room={Math.min(150, a.x * 2)} shade={done ? 0.5 : 1} delay={250} role="here" />
    <Machine key={`to:${there.id}`} place={there} at={b} size={BIG} room={Math.min(150, (width - b.x) * 2)} shade={there.usable ? 1 : 0.55} lit={there.usable && !done} done={done} delay={420} role="there" />
    {route ? <Reveal key={route} on={!done} from={1} duration={300} delay={1200} style={[styles.route, { left: middle.x - 72, top: middle.y + 18 }]}>
      <Text numberOfLines={1} maxFontSizeMultiplier={1.2} style={[styles.routeText, { color: c.accentText, backgroundColor: c.accentDim, borderColor: withAlpha(c.accent, 0.28) }]}>{route}</Text>
    </Reveal> : null}
    {files ? <FilesBadge count={files} line={line} home={plus(a, { x: 29, y: 27 })} end={plus(b, { x: 29, y: 27 })} travel={orbs[0]?.part ?? 0} /> : null}
    {!still && orbs.map((orb) => (orb.sending ? <Dots key={`dots:${orb.name}`} line={line} part={orb.part} clock={clock} /> : null))}
    {[...shown, ...folded.slice(0, 1)].map((orb) => { const place = moveFan(Math.min(orb.slot, ORBS - 1), count);
      return <Orb key={orb.name} orb={orb} rest={orb.slot >= ORBS - 1 ? folded.length : 1} line={line} home={plus(a, place)} end={plus(b, place)} />; })}
    {flight && !still ? <FlyingFile key={flight.key} from={flight.from} to={plus(a, { x: 29, y: 27 })} /> : null}
  </View>;
});

/** A linha até a máquina escolhida: pontilhada, depois cheia, com um brilho correndo enquanto nada acabou. */
function Wire({ line, usable, done, clock }: { line: Curve; usable: boolean; done: boolean; clock: SharedValue<number> }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const d = pathOf(line);
  const length = lengthOf(line);
  const intro = useTo(0.55, 400, 650);
  const draw = useTo(usable ? 1 : 0, 700, 750, IN_OUT);
  const light = useTo(usable && !done ? 1 : 0, 300, 1200);
  const dotted = useAnimatedProps(() => ({ strokeOpacity: intro.value }));
  const solid = useAnimatedProps(() => ({ strokeDashoffset: WHOLE - length * draw.value, strokeOpacity: draw.value > 0.002 ? 1 : 0 }));
  const glint = useAnimatedProps(() => {
    const head = IN_OUT(Math.min(1, ((clock.value % 2.2) / 2.2) * 1.4));
    return { strokeDashoffset: length * 0.09 - length * 1.09 * head, strokeOpacity: 0.75 * light.value * Math.sin(Math.PI * clamp(head)) };
  });
  return <>
    <AnimatedPath d={d} stroke={c.accentText} strokeWidth={2} strokeDasharray={DASH} animatedProps={dotted} />
    <AnimatedPath d={d} stroke={theme.tokens.accent.base} strokeWidth={2.6} strokeDasharray={[WHOLE, WHOLE]} animatedProps={solid} />
    <AnimatedPath d={d} stroke={theme.ink.onAccent} strokeWidth={3} strokeDasharray={[length * 0.09, WHOLE]} animatedProps={glint} />
  </>;
}

/** O traço até a primeira das outras máquinas, que some quando a escolha vira a ida. */
function Branch({ line, to, on }: { line: Curve; to: Point; on: boolean }) {
  const c = useSettingsColors();
  const shown = useTo(on ? 0.8 : 0, 400, 800);
  const props = useAnimatedProps(() => ({ strokeOpacity: shown.value }));
  const p = { x: line[0].x, y: line[0].y + 8 }, q = { x: to.x - 32, y: to.y };
  if (q.x < p.x + 20) return null;
  return <AnimatedPath d={pathOf([p, { x: p.x + 70, y: p.y + 12 }, { x: q.x - 58, y: q.y }, q])} stroke={c.faint} strokeWidth={1.6} strokeDasharray={DASH} animatedProps={props} />;
}

/** O anel que abre na máquina quando uma sessão chega. */
function Landing({ at, count, done }: { at: Point; count: number; done: boolean }) {
  const { theme } = useUnistyles();
  const time = usePulse(count, 0.8);
  const { x, y } = at;
  const props = useAnimatedProps(() => {
    const part = time.value / 0.8;
    const live = part > 0 && part < 1;
    return { d: circle(x, y, mix(34, 66, OUT(clamp(part)))), strokeOpacity: live ? 0.8 * (1 - part) : 0 };
  });
  return <AnimatedPath stroke={done ? theme.tokens.status.success : theme.tokens.accent.base} strokeWidth={2} animatedProps={props} />;
}

function Machine({ place, at, size, room, shade, lit = false, done = false, delay, role, onPress }: {
  place: MovePlace; at: Point; size: number; room: number; shade: number; lit?: boolean; done?: boolean; delay: number; role: 'here' | 'there' | 'other'; onPress?: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const ramp = useAccentRamp();
  const intro = useTo(1, 550, delay, SETTLE);
  const dim = useTo(shade, 300);
  const seen = useAnimatedStyle(() => ({ opacity: clamp(intro.value * 2) * dim.value }));
  const grown = useAnimatedStyle(() => ({ transform: [{ scale: mix(0.8, 1, intro.value) }] }));
  const { elevated, surface } = theme.tokens.bg;
  const round = { width: size, height: size, borderRadius: size * 0.306, borderCurve: 'continuous' } as const;
  const light = (color: string) => ({ boxShadow: `0px 0px 0px 6px ${withAlpha(color, 0.14)}, 0px 10px 34px ${withAlpha(color, 0.42)}` });
  const body = <>
    <Animated.View style={[round, styles.center, grown]}>
      <View style={[StyleSheet.absoluteFill, round, { boxShadow: `0px 8px 22px ${theme.tokens.glass.shadow}` }]}>
        <LinearGradient colors={[misturar(elevated, theme.tokens.text.primary, 0.05), misturar(surface, elevated, 0.5)]} style={[StyleSheet.absoluteFill, round, { borderWidth: 1, borderColor: theme.tokens.border.strong }]} />
      </View>
      {role === 'there' ? <>
        <Reveal on={lit} from={1} duration={300} delay={730} style={StyleSheet.absoluteFill}>
          <View style={[StyleSheet.absoluteFill, round, light(theme.tokens.accent.base)]}><LinearGradient colors={ramp} style={[StyleSheet.absoluteFill, round]} /></View>
        </Reveal>
        <Reveal on={done} from={1} duration={400} style={StyleSheet.absoluteFill}>
          <View style={[StyleSheet.absoluteFill, round, light(theme.tokens.status.success), { backgroundColor: theme.tokens.status.success }]} />
        </Reveal>
      </> : null}
      <Icon name={place.icon} size={size * 0.45} color={done ? theme.ink.onStatus : lit ? theme.ink.onAction : c.text} />
    </Animated.View>
    <Text numberOfLines={1} maxFontSizeMultiplier={1.2} style={[styles.name, size === SMALL && styles.smallName, { color: c.text }]}>{place.name}</Text>
    {place.line && !(role === 'here' && done) ? <Text numberOfLines={role === 'other' ? 1 : 2} maxFontSizeMultiplier={1.2} style={[styles.line, { color: c.muted }]}>{place.line}</Text> : null}
  </>;
  const where = [styles.machine, { left: at.x - room / 2, top: at.y - size / 2, width: room }];
  const label = place.label ? `${place.name}, ${place.label}` : place.name;
  if (role === 'here') return <Animated.View accessible accessibilityLabel={label} style={[where, seen]}>{body}</Animated.View>;
  return <Animated.View style={[where, seen]} pointerEvents={shade ? 'auto' : 'none'}>
    <Pressable accessibilityRole="radio" accessibilityLabel={label} accessibilityState={{ checked: role === 'there' && place.usable, disabled: !place.usable }}
      disabled={!onPress} onPress={onPress} style={({ pressed }) => [styles.press, pressed && styles.pressed]}>{body}</Pressable>
  </Animated.View>;
}

/** O logo do agente sobre a esfera clara, que é a mesma nos dois temas. */
export function MoveSphere({ provider, size }: { provider: string; size: number }) {
  return <View style={[styles.sphere, { width: size, height: size }]}>
    {hasProviderMark(provider) ? <ProviderGlyph provider={provider} size={size * 0.58} inline color={provider === 'codex' ? '#1d1b1e' : providerColor(provider, false)} />
      : <Icon name="Bot" size={size * 0.58} color="#3f3f46" />}
  </View>;
}

function Orb({ orb, rest, line, home, end }: { orb: MoveOrb; rest: number; line: Curve; home: Point; end: Point }) {
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const from = orb.from ?? home;
  const flying = !!orb.from && !still;
  const travel = useTo(orb.part, 700);
  const shown = useTo(1, flying ? 1 : 180, flying ? 0 : 1200);
  const fly = useSharedValue(flying ? 0 : 1);
  useEffect(() => {
    if (!flying) return;
    fly.value = withTiming(1, { duration: 600, easing: Easing.linear });
    return () => cancelAnimation(fly);
  }, [flying, fly]);
  const anim = useAnimatedStyle(() => {
    const at = moveAlong(line, home, end, travel.value);
    const part = IN_OUT(fly.value);
    const lift = Math.sin(Math.PI * part);
    return { opacity: shown.value, transform: [
      { translateX: mix(from.x, at.x, part) }, { translateY: mix(from.y, at.y, part) - 46 * lift },
      { scale: (mix(1.1, 1, part) + 0.12 * lift) * (1 - 0.14 * Math.sin(Math.PI * clamp(travel.value))) },
    ] };
  });
  return <Animated.View pointerEvents="none" style={[styles.orb, anim]}>
    <View style={[styles.sphere, styles.orbFace, { boxShadow: `0px 0px 0px 3px ${theme.tokens.bg.base}, 0px 6px 16px rgba(0,0,0,0.35)` }]}>
      {rest > 1 ? <Text maxFontSizeMultiplier={1} style={styles.rest}>+{rest}</Text> : <MoveSphere provider={orb.provider} size={ORB} />}
    </View>
  </Animated.View>;
}

/** Os pontos que correm a linha enquanto o pacote sobe, até onde ele já chegou. */
function Dots({ line, part, clock }: { line: Curve; part: number; clock: SharedValue<number> }) {
  return <>{[0, 1, 2].map((index) => <Dot key={index} line={line} part={part} index={index} clock={clock} />)}</>;
}

function Dot({ line, part, index, clock }: { line: Curve; part: number; index: number; clock: SharedValue<number> }) {
  const c = useSettingsColors();
  const anim = useAnimatedStyle(() => {
    const run = (clock.value * 0.8 + index / 3) % 1;
    const at = pointAt(line, run * part);
    return { opacity: 0.75 * Math.sin(Math.PI * run), transform: [{ translateX: at.x }, { translateY: at.y }] };
  });
  return <Animated.View pointerEvents="none" style={[styles.dot, { backgroundColor: c.accentText }, anim]} />;
}

function FilesBadge({ count, line, home, end, travel: part }: { count: number; line: Curve; home: Point; end: Point; travel: number }) {
  const { theme } = useUnistyles();
  const intro = useTo(1, 500, 1350, SETTLE);
  const travel = useTo(part, 700);
  const beat = usePulse(count, 0.8);
  const anim = useAnimatedStyle(() => {
    const at = moveAlong(line, home, end, travel.value);
    return { opacity: clamp(intro.value * 2), transform: [{ translateX: at.x }, { translateY: at.y }, { scale: mix(0.8, 1, intro.value) + 0.18 * bump((beat.value - 0.5) / 0.3) }] };
  });
  return <Animated.View pointerEvents="none" style={[styles.files, { borderColor: theme.tokens.bg.base }, anim]}>
    <Text maxFontSizeMultiplier={1} style={styles.filesText}>{count}</Text>
  </Animated.View>;
}

function FlyingFile({ from, to }: { from: Point; to: Point }) {
  const { theme } = useUnistyles();
  const fly = useSharedValue(0);
  useEffect(() => {
    fly.value = withDelay(60, withTiming(1, { duration: 580, easing: Easing.linear }));
    return () => cancelAnimation(fly);
  }, [fly]);
  const anim = useAnimatedStyle(() => {
    const part = IN_OUT(fly.value);
    return { opacity: fly.value >= 1 ? 0 : 1, transform: [{ translateX: mix(from.x, to.x, part) }, { translateY: mix(from.y, to.y, part) - 30 * Math.sin(Math.PI * part) }] };
  });
  return <Animated.View pointerEvents="none" style={[styles.files, { borderColor: theme.tokens.bg.base }, anim]}><Icon name="FileText" size={13} color={FILES_INK} /></Animated.View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: { height: MOVE_STAGE_HEIGHT, zIndex: 3 },
  layer: { position: 'absolute', top: 0, left: 0, overflow: 'visible' },
  machine: { position: 'absolute', alignItems: 'center' },
  press: { alignItems: 'center', width: '100%' },
  pressed: { opacity: 0.7 },
  center: { alignItems: 'center', justifyContent: 'center' },
  name: { marginTop: theme.base.space[1.5], maxWidth: '100%', textAlign: 'center', fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  smallName: { marginTop: theme.base.space[1], fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  line: { textAlign: 'center', fontSize: theme.base.text.xxs, lineHeight: 16 },
  route: { position: 'absolute', width: 160, alignItems: 'center' },
  routeText: { overflow: 'hidden', paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full, borderWidth: 1, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
  sphere: { borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center', backgroundColor: SPHERE },
  orb: { position: 'absolute', left: -ORB / 2, top: -ORB / 2, width: ORB, height: ORB },
  orbFace: { width: ORB, height: ORB },
  rest: { color: '#1d1b1e', fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  dot: { position: 'absolute', left: -3, top: -3, width: 6, height: 6, borderRadius: theme.base.radius.full },
  files: { position: 'absolute', left: -13, top: -13, width: 26, height: 26, borderRadius: theme.base.radius.sm, borderWidth: 2, alignItems: 'center', justifyContent: 'center', backgroundColor: FILES_COLOR },
  filesText: { color: FILES_INK, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
}));
