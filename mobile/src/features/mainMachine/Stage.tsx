import { memo, useEffect, useState, type ComponentProps, type ReactNode } from 'react';
import { Text, View, type StyleProp, type ViewStyle } from 'react-native';
import Animated, {
  cancelAnimation, Easing, useAnimatedProps, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withTiming, type SharedValue,
} from 'react-native-reanimated';
import Svg, { Path } from 'react-native-svg';
import { LinearGradient } from 'expo-linear-gradient';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { misturar } from '../../theme/paleta';
import { Icon, type IconName } from '../../ui/Icon';
import { useSettingsColors, withAlpha } from '../config/colors';
import { CONNECT_MARK_ARCS } from '../connect/markArcs';
import * as m from '@hangar/core/src/paraglide/messages';

// Tempos, curvas e medidas do mock aprovado (docs/mocks/2026-12-26-maquina-principal/mock.html, `?m=mob`).

type Ease = (x: number) => number;
export const OUT: Ease = Easing.bezierFn(0.23, 1, 0.32, 1);
export const IN_OUT: Ease = Easing.bezierFn(0.77, 0, 0.175, 1);
export const EXPO: Ease = Easing.bezierFn(0.16, 1, 0.3, 1);
export const SETTLE: Ease = (x) => {
  'worklet';
  return x <= 0 ? 0 : x >= 1 ? 1 : 1 - Math.exp(-6.2 * x) * Math.cos(8.4 * x);
};

export function mix(a: number, b: number, t: number) { 'worklet'; return a + (b - a) * t; }
export function clamp(x: number) { 'worklet'; return Math.min(1, Math.max(0, x)); }
/** Sobe e desce uma vez enquanto `x` vai de 0 a 1. */
export function bump(x: number) { 'worklet'; return x <= 0 || x >= 1 ? 0 : Math.sin(Math.PI * x); }

export interface Point { x: number; y: number }
export type Curve = [Point, Point, Point, Point];
/** A linha que sai para baixo e chega por cima. */
export function drop(p: Point, q: Point): Curve {
  'worklet';
  const y = (p.y + q.y) / 2;
  return [p, { x: p.x, y }, { x: q.x, y }, q];
}
export function pathOf(c: Curve) {
  'worklet';
  return `M${c[0].x} ${c[0].y}C${c[1].x} ${c[1].y} ${c[2].x} ${c[2].y} ${c[3].x} ${c[3].y}`;
}
export function pointAt(c: Curve, t: number): Point {
  'worklet';
  const u = 1 - t;
  const a = u * u * u, b = 3 * u * u * t, d = 3 * u * t * t, e = t * t * t;
  return { x: a * c[0].x + b * c[1].x + d * c[2].x + e * c[3].x, y: a * c[0].y + b * c[1].y + d * c[2].y + e * c[3].y };
}
export function lengthOf(c: Curve) {
  'worklet';
  let length = 0;
  let last = c[0];
  for (let i = 1; i <= 12; i++) {
    const next = pointAt(c, i / 12);
    length += Math.hypot(next.x - last.x, next.y - last.y);
    last = next;
  }
  return length * 1.02;
}
export function circle(x: number, y: number, r: number) {
  'worklet';
  return `M${x - r} ${y}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0`;
}

// ---- Relógios ----

/** Segundos correndo na thread de UI; parado, cada peça fica no quadro em que está. */
export function useClock(running: boolean): SharedValue<number> {
  const clock = useSharedValue(0);
  useEffect(() => {
    if (!running) return;
    clock.value = withTiming(clock.value + 3600, { duration: 3_600_000, easing: Easing.linear });
    return () => cancelAnimation(clock);
  }, [running, clock]);
  return clock;
}

/** Anda de `start` até `target`; o atraso vale só na ida. Com movimento reduzido, já nasce no fim. */
export function useTo(target: number, duration: number, delay = 0, easing: Ease = OUT, start = 0): SharedValue<number> {
  const still = useReducedMotion();
  const value = useSharedValue(still ? target : start);
  useEffect(() => {
    value.value = still ? target : withDelay(target ? delay : 0, withTiming(target, { duration, easing }));
    return () => cancelAnimation(value);
  }, [target, duration, delay, easing, still, value]);
  return value;
}

/** Segundos desde a última subida de `count`; parado, passa do fim de qualquer `bump`. */
export function usePulse(count: number, seconds: number): SharedValue<number> {
  const still = useReducedMotion();
  const value = useSharedValue(99);
  useEffect(() => {
    if (still || !count) return;
    value.value = 0;
    value.value = withTiming(seconds, { duration: seconds * 1000, easing: Easing.linear });
  }, [count, seconds, still, value]);
  // Só ao desmontar: parado no meio, o clarão ficaria aceso.
  useEffect(() => () => cancelAnimation(value), [value]);
  return value;
}

/** Peça que aparece no lugar com um leve crescer. */
export function Reveal({ on, from = 0.9, duration = 200, delay = 0, spring = false, style, children }: {
  on: boolean; from?: number; duration?: number; delay?: number; spring?: boolean; style?: StyleProp<ViewStyle>; children?: ReactNode;
}) {
  const value = useTo(on ? 1 : 0, spring ? 450 : duration, delay, spring ? SETTLE : OUT);
  const anim = useAnimatedStyle(() => ({ opacity: clamp(value.value * (spring ? 2 : 1)), transform: [{ scale: mix(from, 1, value.value) }] }));
  return <Animated.View pointerEvents="none" style={[style, anim]}>{children}</Animated.View>;
}

/** Os dois tons do botão e da máquina principal. */
export function useAccentRamp(): [string, string] {
  const { theme } = useUnistyles();
  const accent = theme.tokens.accent.base;
  return [misturar(accent, '#ffffff', 0.13), misturar(accent, '#000000', 0.1)];
}

// ---- Cenário ----

export const STAGE_HEIGHT = 318;
export const CHOOSE_Y = 202;
export const MAIN_Y = 150;
export const RECEIVER_Y = 256;
export const MARK_SIZE = 92;
export const MARK_TOP = 18;
export const WIRE_TOP = 96;
export const TILE = 54;
const TILE_RADIUS = 16;
// ponytail: mais que isto não cabe na largura do celular; as outras aparecem só na lista.
export const MAX_NODES = 8;
/** As que cabem no palco, na ordem da lista e sem perder a escolhida. */
export function fitNodes<T>(all: readonly T[], chosen: T | undefined): readonly T[] {
  if (all.length <= MAX_NODES) return all;
  const others = all.filter((one) => one !== chosen).slice(0, MAX_NODES - 1);
  return all.filter((one) => one === chosen || others.includes(one));
}

export type StageBadge = 'ok' | 'later' | 'warn' | null;
export interface StageMachine {
  id: string;
  name: string;
  icon: IconName;
  role: 'main' | 'receives' | 'apart';
  /** Não responde agora: recebe quando ligar. */
  off: boolean;
  /** Quais etapas já começaram a ir para ela. */
  sent: readonly boolean[];
  badge: StageBadge;
}

export interface StagePlace { from: Point; to: Point; size: number; gap: number }

/** Onde cada uma fica na escolha e depois dela: a principal no centro, as que recebem em fila embaixo. */
export function stagePlaces(machines: readonly Pick<StageMachine, 'role'>[], width: number): StagePlace[] {
  const count = machines.length;
  const edge = count > 3 ? 0.13 : count === 3 ? 0.2 : 0.3;
  const receivers = machines.filter((machine) => machine.role === 'receives').length;
  const low = receivers > 2 ? 0.17 : 0.3;
  const gap = Math.min(count > 1 ? (1 - 2 * edge) / (count - 1) : 1, receivers > 1 ? (1 - 2 * low) / (receivers - 1) : 1) * width;
  let next = 0;
  return machines.map((machine, index) => {
    const from = { x: count > 1 ? (edge + ((1 - 2 * edge) * index) / (count - 1)) * width : width / 2, y: CHOOSE_Y };
    const at = machine.role === 'receives' ? next++ : 0;
    const to = machine.role === 'main' ? { x: width / 2, y: MAIN_Y }
      : machine.role === 'receives' ? { x: (receivers > 1 ? low + ((1 - 2 * low) * at) / (receivers - 1) : 0.5) * width, y: RECEIVER_Y } : from;
    return { from, to, gap, size: Math.min(1, gap / (TILE + 14)) };
  });
}

const STEP_ICONS: readonly IconName[] = ['SlidersHorizontal', 'Key', 'FileText'];
export type StagePhase = 'choose' | 'linking' | 'done';

/** A marca no alto, as máquinas, as linhas e os ícones que viajam. `beats`: quantas etapas já começaram. */
export const Stage = memo(function Stage({ machines: all, picked, phase, beats, width, clock }: {
  machines: readonly StageMachine[]; picked: boolean; phase: StagePhase; beats: number; width: number; clock: SharedValue<number>;
}) {
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const machines = fitNodes(all, all.find((machine) => machine.role === 'main'));
  const places = stagePlaces(machines, width);
  const moving = phase !== 'choose';
  const move = useTo(moving ? 1 : 0, 850, 350, IN_OUT);
  const hub = { x: width / 2, y: MAIN_Y };
  const receivers = machines.flatMap((machine, index) => machine.role === 'receives' ? [{ machine, to: places[index].to }] : []);
  return <View style={{ width, height: STAGE_HEIGHT }} accessibilityElementsHidden importantForAccessibility="no-hide-descendants" pointerEvents="none">
    <Svg width={width} height={STAGE_HEIGHT} style={styles.layer} fill="none" strokeLinecap="round">
      {!still && beats ? [0, 1, 2].map((ring) => <Ring key={ring} ring={ring} beats={beats} at={hub} />) : null}
      {machines.map((machine, index) => <MarkWire key={machine.id} place={places[index]} index={index} main={picked && machine.role === 'main'}
        apart={machine.role === 'apart'} moving={moving} middle={width / 2} move={move} clock={clock} />)}
      {receivers.map(({ machine, to }, index) => <JoinWire key={machine.id} from={hub} to={to} index={index} off={machine.off} on={moving}
        flowing={phase === 'linking'} clock={clock} />)}
    </Svg>
    <Mark clock={clock} phase={phase} style={{ position: 'absolute', top: MARK_TOP, left: (width - MARK_SIZE) / 2 }} />
    {machines.map((machine, index) => <Node key={machine.id} machine={machine} place={places[index]} index={index} main={picked && machine.role === 'main'}
      picked={picked} moving={moving} beats={beats} middle={width / 2} move={move} clock={clock} background={theme.tokens.bg.base} />)}
    {!still && moving ? receivers.flatMap(({ machine, to }, order) => STEP_ICONS.map((icon, step) => machine.sent[step]
      ? <Packet key={`${machine.id}:${icon}`} icon={icon} curve={drop({ x: hub.x, y: hub.y + 28 }, { x: to.x, y: to.y - 28 })} delay={order * 50} short={machine.off} /> : null)) : null}
  </View>;
});

export const AnimatedPath = Animated.createAnimatedComponent(Path);
type PathMotion = ComponentProps<typeof AnimatedPath>['animatedProps'];
// Traço maior que qualquer linha: só o deslocamento anda, porque a lista do tracejado não se anima no nativo.
export const WHOLE = 4000;
export const DASH = [2, 7];
export function flow(clock: number) { 'worklet'; return -((clock * 14) % 9); }
/** Quanto da linha cheia já foi desenhado, da primeira ponta para a outra. */
export function drawnPart(length: number, part: number) { 'worklet'; return { strokeDashoffset: WHOLE - length * part, strokeOpacity: part > 0.002 ? 1 : 0 }; }

/** Uma linha do palco: a cheia por cima da pontilhada. Sem `d`, o caminho vem de `solid` e `dots`, que o animam. */
export function Wire({ d, solid, width, dots, dotsWidth }: { d?: string; solid: PathMotion; width: number; dots?: PathMotion; dotsWidth?: number }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  return <>
    {dots ? <AnimatedPath d={d} stroke={c.accentText} strokeWidth={dotsWidth} strokeDasharray={DASH} animatedProps={dots} /> : null}
    <AnimatedPath d={d} stroke={theme.tokens.accent.base} strokeWidth={width} strokeDasharray={[WHOLE, WHOLE]} animatedProps={solid} />
  </>;
}

/** Da marca até a máquina: pontilhada para as que esperam a escolha, cheia para a principal. */
function MarkWire({ place, index, main, apart, moving, middle, move, clock }: {
  place: StagePlace; index: number; main: boolean; apart: boolean; moving: boolean; middle: number;
  move: SharedValue<number>; clock: SharedValue<number>;
}) {
  const intro = useTo(1, 500, 1400 + index * 80);
  const dim = useTo(apart ? 1 : 0, 200);
  const gone = useTo(moving && !main ? 1 : 0, 250, 100);
  const chosen = useTo(main ? 1 : 0, 400, 80);
  const draw = useTo(main ? 1 : 0, 500, 100, IN_OUT);
  const { from, to } = place;
  const curve = (m: number): Curve => {
    'worklet';
    return drop({ x: middle, y: WIRE_TOP }, { x: mix(from.x, to.x, m), y: mix(from.y, to.y, m) - 30 });
  };
  const dotted = useAnimatedProps(() => ({
    d: pathOf(curve(move.value)), strokeDashoffset: flow(clock.value),
    strokeOpacity: 0.5 * intro.value * (1 - dim.value) * (1 - gone.value) * (1 - chosen.value),
  }));
  const solid = useAnimatedProps(() => {
    const line = curve(move.value);
    return { d: pathOf(line), ...drawnPart(lengthOf(line), draw.value) };
  });
  return <Wire dots={dotted} dotsWidth={1.6} solid={solid} width={2.4} />;
}

/** Da principal até quem recebe; a desligada fica pontilhada. */
function JoinWire({ from, to, index, off, on, flowing, clock }: {
  from: Point; to: Point; index: number; off: boolean; on: boolean; flowing: boolean; clock: SharedValue<number>;
}) {
  const line = drop({ x: from.x, y: from.y + 28 }, { x: to.x, y: to.y - 28 });
  const length = lengthOf(line);
  const d = pathOf(line);
  const draw = useTo(on && !off ? 1 : 0, 500, 950 + index * 120, IN_OUT);
  const wait = useTo(on && off ? 0.55 : 0, 400, 1000);
  const dotted = useAnimatedProps(() => ({ strokeDashoffset: flowing ? flow(clock.value) : 0, strokeOpacity: wait.value }));
  const solid = useAnimatedProps(() => drawnPart(length, draw.value));
  return <Wire d={d} dots={dotted} dotsWidth={1.8} solid={solid} width={2.6} />;
}

/** Onda que sai da principal quando a etapa parte. */
export function Ring({ ring, beats, at }: { ring: number; beats: number; at: Point }) {
  const { theme } = useUnistyles();
  const time = usePulse(beats, 1.4);
  const { x, y } = at;
  const props = useAnimatedProps(() => {
    const u = (time.value - ring * 0.13) / 1.1;
    const live = u > 0 && u < 1;
    return { d: circle(x, y, 30 + OUT(clamp(u)) * 120), strokeOpacity: live ? (1 - u) * 0.5 : 0 };
  });
  return <AnimatedPath stroke={theme.tokens.accent.base} strokeWidth={1.4} animatedProps={props} />;
}

/** O quadrado claro que viaja pelas linhas. */
export function usePacketLook() {
  const { theme } = useUnistyles();
  const accent = theme.tokens.accent.base;
  return { backgroundColor: misturar('#ffffff', accent, 0.15), boxShadow: `0px 0px 22px ${withAlpha(accent, 0.85)}` };
}

export function Packet({ icon, curve, delay, short, duration = 1000 }: { icon: IconName; curve: Curve; delay: number; short: boolean; duration?: number }) {
  const { theme } = useUnistyles();
  const look = usePacketLook();
  const time = useSharedValue(0);
  useEffect(() => {
    time.value = withDelay(delay, withTiming(1, { duration, easing: Easing.linear }));
    return () => cancelAnimation(time);
  }, [delay, duration, time]);
  const anim = useAnimatedStyle(() => {
    const s = time.value;
    const at = pointAt(curve, IN_OUT(clamp(s / 0.8)) * (short ? 0.5 : 1));
    return {
      opacity: OUT(clamp(s / 0.12)) * (1 - clamp(short ? (s - 0.7) / 0.3 : (s - 0.72) / 0.1)),
      transform: [{ translateX: at.x }, { translateY: at.y }, { scale: mix(0.8, 1, OUT(clamp(s / 0.2))) }],
    };
  });
  return <Animated.View style={[styles.packet, look, anim]}>
    <Icon name={icon} size={16} color={misturar(theme.tokens.accent.base, '#000000', 0.35)} />
  </Animated.View>;
}

function Node({ machine, place, index, main, picked, moving, beats, middle, move, clock, background }: {
  machine: StageMachine; place: StagePlace; index: number; main: boolean; picked: boolean; moving: boolean; beats: number; middle: number;
  move: SharedValue<number>; clock: SharedValue<number>; background: string;
}) {
  const c = useSettingsColors();
  const { from, to, size, gap } = place;
  const apart = machine.role === 'apart';
  const intro = useTo(1, 500, 950 + index * 80, EXPO);
  const pop = useTo(main ? 1 : 0, 700, 80, SETTLE);
  const faded = useTo(picked && !main ? 1 : 0, 400, 80);
  const left = useTo(apart ? 1 : 0, 200);
  const under = useTo(main && moving ? 0 : 1, 200, 0);
  const beside = useTo(main && moving ? 1 : 0, 300, 1000);
  // O pacote que não chega (máquina desligada) não acende ninguém.
  const arrived = usePulse(machine.off ? 0 : machine.sent.filter(Boolean).length, 1.3);
  const beat = usePulse(main ? beats : 0, 0.3);
  const base = machine.off ? 0.62 : 1;
  const anim = useAnimatedStyle(() => {
    const at = move.value;
    const n = intro.value;
    const drift = Math.sin(clock.value * 1.8 + index * 1.4) * 2.2 * (1 - at) * n;
    return {
      opacity: n * base * (1 - 0.65 * left.value) * (1 - left.value * at) * mix(1, 0.6, faded.value * (1 - at)),
      transform: [
        { translateX: mix(from.x, to.x, at) }, { translateY: mix(from.y, to.y, at) + (1 - n) * 12 + drift },
        { scale: size * mix(0.9, 1, n) * (1 + 0.1 * pop.value) * (1 + 0.09 * bump((arrived.value - 0.72) / 0.34)) * (1 - 0.05 * bump(beat.value / 0.26)) },
      ],
    };
  });
  const flash = useAnimatedStyle(() => ({ opacity: 0.55 * bump((arrived.value - 0.7) / 0.6) }));
  const name = useAnimatedStyle(() => ({ opacity: under.value }));
  const title = useAnimatedStyle(() => ({ opacity: beside.value }));
  const label = Math.min(150, gap / size - 4);
  return <Animated.View style={[styles.node, anim]}>
    <Tile icon={machine.icon} lit={main}><Animated.View style={[StyleSheet.absoluteFill, flash]}><TileLight /></Animated.View></Tile>
    <Animated.Text numberOfLines={1} style={[styles.under, { color: c.text, width: label, left: (TILE - label) / 2 }, name]}>{machine.name}</Animated.Text>
    {main ? <Animated.View style={[styles.beside, { width: Math.max(80, middle - TILE - 6) }, title]}>
      <Text numberOfLines={1} style={[styles.besideName, { color: c.text }]}>{machine.name}</Text>
      <Text numberOfLines={1} style={[styles.besideRole, { color: c.accentText }]}>{m.main_machine_badge()}</Text>
    </Animated.View> : null}
    {machine.badge ? <NodeBadge kind={machine.badge} delay={machine.badge === 'later' ? 350 : 50 + index * 100} ring={background} /> : null}
  </Animated.View>;
}

export function TileLight() {
  const { theme } = useUnistyles();
  const accent = theme.tokens.accent.base;
  return <View style={[StyleSheet.absoluteFill, styles.tile, { boxShadow: `0px 0px 0px 6px ${withAlpha(accent, 0.16)}, 0px 10px 34px ${withAlpha(accent, 0.5)}` }]}>
    <LinearGradient colors={useAccentRamp()} style={[StyleSheet.absoluteFill, styles.tile]} />
  </View>;
}

/** O fundo do quadrado apagado. */
export function TileBack() {
  const { theme } = useUnistyles();
  const { elevated, surface } = theme.tokens.bg;
  return <View style={[StyleSheet.absoluteFill, styles.tile, { boxShadow: `0px 8px 22px ${theme.tokens.glass.shadow}` }]}>
    <LinearGradient colors={[misturar(elevated, theme.tokens.text.primary, 0.05), misturar(surface, elevated, 0.5)]}
      style={[StyleSheet.absoluteFill, styles.tile, { borderWidth: 1, borderColor: theme.tokens.border.strong }]} />
  </View>;
}

/** `steady`: já nasce acesa, sem a entrada. `face`: o desenho no lugar do ícone. */
export function Tile({ icon, face, lit, steady = false, children }: { icon: IconName; face?: ReactNode; lit: boolean; steady?: boolean; children?: ReactNode }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  return <View style={[styles.tile, styles.center]}>
    <TileBack />
    {steady ? <TileLight /> : <Reveal on={lit} from={1} duration={400} delay={80} style={StyleSheet.absoluteFill}><TileLight /></Reveal>}
    {children}
    {face ?? <Icon name={icon} size={25} color={lit ? theme.ink.onAction : c.text} />}
  </View>;
}

export function NodeBadge({ kind, delay, ring }: { kind: Exclude<StageBadge, null>; delay: number; ring: string }) {
  const { theme } = useUnistyles();
  const { status, text, bg } = theme.tokens;
  const back = kind === 'ok' ? status.success : kind === 'warn' ? status.warning : misturar(bg.elevated, text.primary, 0.2);
  return <Reveal on spring from={0.6} delay={delay} style={[styles.badge, { backgroundColor: back, boxShadow: `0px 0px 0px 3px ${ring}` }]}>
    <Icon name={kind === 'ok' ? 'Check' : kind === 'warn' ? 'TriangleAlert' : 'Clock'} size={13} color={kind === 'later' ? text.primary : text.inverse} />
  </Reveal>;
}

// ---- Marca ----

/** A marca da ConnectMark, que respira enquanto espera, ondula enquanto envia e assenta no fim. */
export function Mark({ clock, phase, style }: { clock: SharedValue<number>; phase: StagePhase; style: ViewStyle }) {
  const end = usePulse(phase === 'done' ? 1 : 0, 0.6);
  const anim = useAnimatedStyle(() => ({ transform: [{ scale: 1 + 0.09 * bump(end.value / 0.6) }] }));
  return <Animated.View style={[styles.mark, style, anim]}>
    {CONNECT_MARK_ARCS.map((arc, order) => <MarkArc key={arc.d} arc={arc} order={order} clock={clock} phase={phase} />)}
  </Animated.View>;
}

// Uma View por arco: a onda só mexe na opacidade, sem redesenhar o SVG a cada quadro.
function MarkArc({ arc, order, clock, phase }: { arc: (typeof CONNECT_MARK_ARCS)[number]; order: number; clock: SharedValue<number>; phase: StagePhase }) {
  const { theme } = useUnistyles();
  const live = useReducedMotion() ? 0 : 1;
  const { length } = arc;
  const entry = useTo(1, 520 - order * 40, 350 + order * 160);
  const warm = useTo(1, 600, 1550);
  const busy = useTo(phase === 'linking' ? 1 : 0, 300);
  const end = useTo(phase === 'done' ? 1 : 0, 400, (2 - order) * 110);
  const props = useAnimatedProps(() => ({ strokeDashoffset: (length + 1) * (1 - entry.value) }));
  const anim = useAnimatedStyle(() => {
    const rest = 1 - 0.18 * warm.value * (1 - Math.cos(clock.value * 2.6 - order * 0.7));
    const wave = 0.42 + 0.58 * Math.pow(0.5 + 0.5 * Math.sin(clock.value * 5.4 + order * 1.25), 1.6);
    return { opacity: mix(1, mix(mix(rest, wave, busy.value), 1, end.value), live) };
  });
  return <Animated.View style={[StyleSheet.absoluteFill, anim]}>
    <Svg width={MARK_SIZE} height={MARK_SIZE} viewBox="0 0 200 200" fill="none" stroke={theme.tokens.accent.base} strokeWidth={13} strokeLinecap="round">
      <AnimatedPath d={arc.d} strokeDasharray={[length, length + 2]} animatedProps={props} />
    </Svg>
  </Animated.View>;
}

// ---- Palco de decidir ----

// Tempos e medidas do mock aprovado (docs/mocks/2026-12-27-decidir-diferencas/mock.html, `?m=mob`).
export const DECIDE_HEIGHT = 150;
const DECIDE_Y = 82;
const DECIDE_SIZE = 0.86;
/** Do palco da escolha para o compacto. */
export const SHRINK_MS = 700;
const FLIGHT_MS = 560;
const SECOND_LEG_MS = 500;
/** Uma viagem inteira: de onde está, à principal e às outras. */
export const TRIP_MS = SECOND_LEG_MS + FLIGHT_MS + 140;
/** No teto o ícone para, para um envio parado não animar para sempre. */
const MAX_TRIPS = 30;

export interface DecideStop { id: string; name: string; icon: IconName; face?: ReactNode; badge: StageBadge }
/** `from`: a parada de onde sai; sem ela, da principal. */
export interface DecideCargo { icon: IconName; from: string | null }

function useTrip(on: boolean): number {
  const still = useReducedMotion();
  const [trip, setTrip] = useState(1);
  useEffect(() => {
    if (!on || still) return;
    const timer = setInterval(() => setTrip((now) => Math.min(now + 1, MAX_TRIPS + 1)), TRIP_MS);
    return () => { clearInterval(timer); setTrip(1); };
  }, [on, still]);
  return on && !still && trip <= MAX_TRIPS ? trip : 0;
}

/** O arco entre a principal e uma máquina ao lado dela; `reach`: a distância do centro de cada quadrado até a ponta. */
export function arc(main: Point, to: Point, reach = 31): Curve {
  'worklet';
  const side = to.x < main.x ? -1 : 1;
  const p = { x: main.x + side * reach, y: main.y - 4 }, q = { x: to.x - side * reach, y: to.y - 4 };
  return [p, { x: p.x + side * 16, y: p.y - 20 }, { x: q.x - side * 16, y: q.y - 20 }, q];
}

/** Uma no meio e as outras aos lados; com uma só, uma de cada lado (`outward`: a do meio à esquerda). `gap`: a distância entre elas. */
export function sidePlaces(others: number, width: number, y: number, outward = false): { hub: Point; spots: Point[]; gap: number } {
  const alone = others < 2;
  return {
    hub: { x: width * (alone ? outward ? 0.3 : 0.7 : 0.5), y },
    spots: Array.from({ length: others }, (_, index) => ({ x: width * (alone ? outward ? 0.7 : 0.3 : index ? 0.8 : 0.2), y })),
    gap: width * (alone ? 0.4 : 0.3),
  };
}

/** A principal no meio e as outras aos lados. `shrink`: 0 é o fim da escolha, 1 o palco compacto. `outward`: tudo sai dela para uma só, da esquerda para a direita. `idle`: nada passou pelas linhas ainda. */
export function DecideStage({ main, others, cargo, moving, width, shrink, outward = false, idle = false }: {
  main: DecideStop; others: readonly DecideStop[]; cargo: readonly DecideCargo[]; moving: boolean; width: number; shrink: SharedValue<number>; outward?: boolean; idle?: boolean;
}) {
  const { theme } = useUnistyles();
  const trip = useTrip(moving && cargo.length > 0);
  const [before, ...after] = stagePlaces([{ role: 'main' }, ...others.map(() => ({ role: 'receives' as const }))], width).map((place) => place.to);
  const { hub, spots, gap } = sidePlaces(others.length, width, DECIDE_Y, outward);
  const load = trip ? cargo[(trip - 1) % cargo.length] : null;
  const source = load ? others.findIndex((stop) => stop.id === load.from) : -1;
  // O segundo trecho sai da principal quando o primeiro chega nela.
  const start = source < 0 ? 0 : SECOND_LEG_MS;
  return <View style={{ width, height: DECIDE_HEIGHT }} accessibilityElementsHidden importantForAccessibility="no-hide-descendants" pointerEvents="none">
    <FadingMark shrink={shrink} left={(width - MARK_SIZE) / 2} />
    <Svg width={width} height={STAGE_HEIGHT} style={styles.layer} fill="none" strokeLinecap="round">
      {others.map((stop, index) => <Link key={`${stop.id}:${idle}`} from={[before, after[index]]} to={[hub, spots[index]]} shrink={shrink} idle={idle} />)}
    </Svg>
    {others.map((stop, index) => <DecideNode key={stop.id} stop={stop} picked={outward} from={after[index]} to={spots[index]} gap={gap} order={index + 1} shrink={shrink} ring={theme.tokens.bg.base}
      trip={load && index !== source ? trip : 0} arrives={start + FLIGHT_MS * 0.8} />)}
    <DecideNode stop={main} lit from={before} to={hub} gap={gap} order={0} shrink={shrink} ring={theme.tokens.bg.base} trip={load && source >= 0 ? trip : 0} arrives={FLIGHT_MS * 0.8} />
    {load ? <Flight key={trip} icon={load.icon} first={source < 0 ? null : arc(hub, spots[source])} rest={spots.filter((_, index) => index !== source).map((spot) => arc(hub, spot))} start={start} /> : null}
  </View>;
}

function Flight({ icon, first, rest, start }: { icon: IconName; first: Curve | null; rest: readonly Curve[]; start: number }) {
  return <>
    {first ? <Packet icon={icon} curve={[first[3], first[2], first[1], first[0]]} delay={0} short={false} duration={FLIGHT_MS} /> : null}
    {rest.map((curve, index) => <Packet key={index} icon={icon} curve={curve} delay={start} short={false} duration={FLIGHT_MS} />)}
  </>;
}

function FadingMark({ shrink, left }: { shrink: SharedValue<number>; left: number }) {
  const { theme } = useUnistyles();
  const anim = useAnimatedStyle(() => ({ opacity: 1 - clamp(shrink.value * 2.4) }));
  return <Animated.View style={[styles.mark, { position: 'absolute', top: MARK_TOP, left }, anim]}>
    <Svg width={MARK_SIZE} height={MARK_SIZE} viewBox="0 0 200 200" fill="none" stroke={theme.tokens.accent.base} strokeWidth={13} strokeLinecap="round">
      {CONNECT_MARK_ARCS.map(({ d }) => <Path key={d} d={d} />)}
    </Svg>
  </Animated.View>;
}

function Link({ from, to, shrink, idle }: { from: readonly [Point, Point]; to: readonly [Point, Point]; shrink: SharedValue<number>; idle: boolean }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const open = drop({ x: from[0].x, y: from[0].y + 28 }, { x: from[1].x, y: from[1].y - 28 });
  const small = arc(to[0], to[1]);
  const props = useAnimatedProps(() => {
    const at = (index: number): Point => ({ x: mix(open[index].x, small[index].x, shrink.value), y: mix(open[index].y, small[index].y, shrink.value) });
    return { d: pathOf([at(0), at(1), at(2), at(3)]) };
  });
  return idle ? <AnimatedPath stroke={c.accentText} strokeWidth={1.8} strokeOpacity={0.5} strokeDasharray={DASH} animatedProps={props} />
    : <AnimatedPath stroke={theme.tokens.accent.base} strokeWidth={2.6} animatedProps={props} />;
}

function DecideNode({ stop, lit = false, picked = false, from, to, gap, order, shrink, ring, trip, arrives }: {
  stop: DecideStop; lit?: boolean; picked?: boolean; from: Point; to: Point; gap: number; order: number; shrink: SharedValue<number>; ring: string;
  /** A viagem que chega aqui; zero, nenhuma. */
  trip: number; arrives: number;
}) {
  const c = useSettingsColors();
  const lead = arrives / 1000;
  const time = usePulse(trip, lead + 0.4);
  const label = Math.min(150, gap / DECIDE_SIZE - 4);
  const anim = useAnimatedStyle(() => ({
    transform: [
      { translateX: mix(from.x, to.x, shrink.value) }, { translateY: mix(from.y, to.y, shrink.value) },
      { scale: mix(1, DECIDE_SIZE, shrink.value) * (1 + 0.07 * bump((time.value - lead) / 0.35)) },
    ],
  }));
  // Na escolha o nome da principal fica ao lado dela; aqui, embaixo como os outros.
  const name = useAnimatedStyle(() => ({ opacity: lit ? clamp(shrink.value * 2 - 1) : 1 }));
  return <Animated.View style={[styles.node, anim]}>
    <Tile icon={stop.icon} face={stop.face} lit={lit} steady={lit}>{picked ? <View style={[StyleSheet.absoluteFill, styles.tile, styles.picked, { borderColor: c.accent, boxShadow: `0px 0px 0px 5px ${withAlpha(c.accent, 0.14)}` }]} /> : null}</Tile>
    <Animated.Text numberOfLines={1} style={[styles.under, { color: c.text, width: label, left: (TILE - label) / 2 }, name]}>{stop.name}</Animated.Text>
    {stop.badge ? <NodeBadge kind={stop.badge} delay={order * 100} ring={ring} /> : null}
  </Animated.View>;
}

const styles = StyleSheet.create((theme) => ({
  layer: { position: 'absolute', top: 0, left: 0, overflow: 'visible' },
  node: { position: 'absolute', left: -TILE / 2, top: -TILE / 2, width: TILE, height: TILE },
  tile: { width: TILE, height: TILE, borderRadius: TILE_RADIUS, borderCurve: 'continuous' },
  picked: { borderWidth: 2 },
  center: { alignItems: 'center', justifyContent: 'center' },
  under: { position: 'absolute', top: TILE + 8, textAlign: 'center', fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  beside: { position: 'absolute', top: 7, left: TILE + 11 },
  besideName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  besideRole: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
  badge: { position: 'absolute', left: TILE / 2 + 13, top: -8, width: 22, height: 22, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  packet: { position: 'absolute', left: -14, top: -14, width: 28, height: 28, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  mark: { width: MARK_SIZE, height: MARK_SIZE },
}));
