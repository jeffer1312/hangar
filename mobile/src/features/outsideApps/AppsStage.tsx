import { memo } from 'react';
import { Text, View } from 'react-native';
import Animated, { useAnimatedProps, useAnimatedStyle, useReducedMotion, type SharedValue } from 'react-native-reanimated';
import Svg from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { OUTSIDE_APPS, outsideAppName, type OutsideAppEntry, type OutsideAppKind } from '@hangar/core';
import { useSettingsColors } from '../config/colors';
import {
  CHOOSE_Y, drawnPart, drop, EXPO, flow, IN_OUT, lengthOf, MAIN_Y, Mark, MARK_SIZE, MARK_TOP, mix, bump, NodeBadge, Packet, pathOf, RECEIVER_Y, Ring, SETTLE,
  STAGE_HEIGHT, Tile, TILE, TileLight, usePulse, useTo, Wire, WIRE_TOP, type Curve, type StagePhase,
} from '../mainMachine/Stage';
import { AppLogo } from './AppLogo';
import { ABILITIES, ABILITY_TRIP, abilityStart, type Ability } from './model';

// Tempos, curvas e medidas do mock aprovado (apps de fora, cena v3, celular).

export type AppsPhase = 'choose' | 'steps' | 'allow' | 'linking' | 'done';
/** O app escolhido espera mais abaixo e sobe quando as permissões entram sob ele. */
const WAIT_DROP = 34;

const spot = (index: number, count: number, width: number) => (0.13 + (0.74 * index) / (count - 1)) * width;
const fit = (count: number, width: number) => Math.min(1, (0.74 * width) / (count - 1) / (TILE + 14));
const labelWidth = (count: number, width: number, size: number) => (0.74 * width) / (count - 1) / size - 4;

/** A marca no alto, os apps e, autorizado o escolhido, o que ele passa a alcançar. `beats`: quantas ondas já saíram dele. */
export const AppsStage = memo(function AppsStage({ chosen, name, status, connected, phase, waiting, beats, width, clock }: {
  chosen: OutsideAppKind | null;
  /** Nome e situação ao lado do escolhido. */
  name: string; status: string;
  /** Os já conectados, com o selo. */
  connected: readonly OutsideAppKind[];
  phase: AppsPhase; waiting: boolean; beats: number; width: number; clock: SharedValue<number>;
}) {
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const moving = phase !== 'choose';
  const asked = phase === 'allow' || phase === 'linking' || phase === 'done';
  const sent = phase === 'linking' || phase === 'done';
  const move = useTo(moving ? 1 : 0, 800, 250, IN_OUT);
  const rise = useTo(asked ? 1 : 0, 600, 100, IN_OUT);
  const mark: StagePhase = phase === 'linking' || (phase === 'steps' && waiting) ? 'linking' : phase === 'allow' || phase === 'done' ? 'done' : 'choose';
  const hub = { x: width / 2, y: asked ? MAIN_Y : MAIN_Y + WAIT_DROP };
  const below = ABILITIES.map((_, index) => ({ x: spot(index, ABILITIES.length, width), y: RECEIVER_Y }));
  const lines = below.map((at) => drop({ x: width / 2, y: MAIN_Y + 28 }, { x: at.x, y: at.y - 28 }));
  return <View style={{ width, height: STAGE_HEIGHT }} accessibilityElementsHidden importantForAccessibility="no-hide-descendants" pointerEvents="none">
    <Svg width={width} height={STAGE_HEIGHT} style={styles.layer} fill="none" strokeLinecap="round">
      {!still && moving && beats ? [0, 1, 2].map((ring) => <Ring key={ring} ring={ring} beats={beats} at={hub} />) : null}
      {OUTSIDE_APPS.map((app, index) => <AppWire key={app.kind} x={spot(index, OUTSIDE_APPS.length, width)} index={index} middle={width / 2}
        lit={app.kind === chosen} moving={moving} joined={asked} move={move} rise={rise} clock={clock} />)}
      {moving ? lines.map((line, index) => <AbilityWire key={ABILITIES[index].id} line={line} index={index} on={asked} sent={sent} clock={clock} />) : null}
    </Svg>
    <Mark clock={clock} phase={mark} style={{ position: 'absolute', top: MARK_TOP, left: (width - MARK_SIZE) / 2 }} />
    {OUTSIDE_APPS.map((app, index) => <AppNode key={app.kind} app={app} x={spot(index, OUTSIDE_APPS.length, width)} index={index} width={width} lit={app.kind === chosen}
      picked={chosen !== null} moving={moving} joined={asked} name={name} status={status} beats={beats} ring={theme.tokens.bg.base}
      badge={app.kind === chosen && moving ? phase === 'done' : connected.includes(app.kind)} move={move} rise={rise} clock={clock} />)}
    {moving ? ABILITIES.map((ability, index) => <AbilityNode key={ability.id} ability={ability} x={below[index].x} index={index} width={width} on={asked} sent={sent}
      ring={theme.tokens.bg.base} />) : null}
    {!still && sent ? lines.map((line, index) => <Packet key={ABILITIES[index].id} icon="Key" curve={line} delay={abilityStart(index)} short={false} duration={940} />) : null}
  </View>;
});

/** Da marca até o app: pontilhada enquanto ele não pediu para entrar, cheia depois. */
function AppWire({ x, index, middle, lit, moving, joined, move, rise, clock }: {
  x: number; index: number; middle: number; lit: boolean; moving: boolean; joined: boolean; move: SharedValue<number>; rise: SharedValue<number>; clock: SharedValue<number>;
}) {
  const intro = useTo(1, 500, 1400 + index * 80);
  const gone = useTo(moving && !lit ? 1 : 0, 250, 100);
  const draw = useTo(lit && joined ? 1 : 0, 600, 0, IN_OUT);
  const curve = (m: number, r: number): Curve => {
    'worklet';
    return drop({ x: middle, y: WIRE_TOP }, { x: mix(x, middle, m), y: mix(CHOOSE_Y, mix(MAIN_Y + WAIT_DROP, MAIN_Y, r), m) - 30 });
  };
  const dotted = useAnimatedProps(() => ({ d: pathOf(curve(lit ? move.value : 0, rise.value)), strokeDashoffset: flow(clock.value), strokeOpacity: 0.5 * intro.value * (1 - gone.value) }));
  const solid = useAnimatedProps(() => {
    const line = curve(lit ? move.value : 0, rise.value);
    return { d: pathOf(line), ...drawnPart(lengthOf(line), draw.value) };
  });
  return <Wire dots={dotted} dotsWidth={1.6} solid={solid} width={2.4} />;
}

function AbilityWire({ line, index, on, sent, clock }: { line: Curve; index: number; on: boolean; sent: boolean; clock: SharedValue<number> }) {
  const length = lengthOf(line);
  const shown = useTo(on ? 0.5 : 0, 400, 600);
  const draw = useTo(sent ? 1 : 0, 700, abilityStart(index), IN_OUT);
  const dotted = useAnimatedProps(() => ({ strokeDashoffset: flow(clock.value), strokeOpacity: shown.value }));
  const solid = useAnimatedProps(() => drawnPart(length, draw.value));
  return <Wire d={pathOf(line)} dots={dotted} dotsWidth={1.8} solid={solid} width={2.6} />;
}

function AppNode({ app, x, index, width, lit, picked, moving, joined, name, status, beats, ring, badge, move, rise, clock }: {
  app: OutsideAppEntry; x: number; index: number; width: number; lit: boolean; picked: boolean; moving: boolean; joined: boolean; name: string; status: string;
  beats: number; ring: string; badge: boolean; move: SharedValue<number>; rise: SharedValue<number>; clock: SharedValue<number>;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const middle = width / 2;
  const size = fit(OUTSIDE_APPS.length, width);
  const label = labelWidth(OUTSIDE_APPS.length, width, size);
  const intro = useTo(1, 500, 950 + index * 80, EXPO);
  const pop = useTo(lit ? 1 : 0, 700, 80, SETTLE);
  const faded = useTo(picked && !lit ? 1 : 0, 400, 80);
  const gone = useTo(moving && !lit ? 1 : 0, 300, 100);
  const under = useTo(lit && moving ? 0 : 1, 200);
  const beside = useTo(lit && moving ? 1 : 0, 300, 800);
  const beat = usePulse(beats, 0.5);
  const arrival = usePulse(lit && joined ? 1 : 0, 0.5);
  const anim = useAnimatedStyle(() => {
    const at = lit ? move.value : 0;
    const n = intro.value;
    const drift = Math.sin(clock.value * 1.8 + index * 1.4) * 2.2 * (1 - at) * n;
    const center = mix(MAIN_Y + WAIT_DROP, MAIN_Y, rise.value);
    const beaten = lit ? bump(beat.value / 0.4) : 0;
    return {
      opacity: n * (1 - gone.value) * mix(1, 0.6, faded.value),
      transform: [
        { translateX: mix(x, middle, at) }, { translateY: mix(CHOOSE_Y, center, at) + (1 - n) * 12 + gone.value * 14 + drift },
        { scale: mix(size, 1, at) * mix(0.9, 1, n) * (1 + 0.1 * pop.value) * (1 + 0.08 * bump(arrival.value / 0.4)) * (1 - 0.035 * beaten) },
      ],
    };
  });
  const nameUnder = useAnimatedStyle(() => ({ opacity: under.value }));
  const nameBeside = useAnimatedStyle(() => ({ opacity: beside.value }));
  return <Animated.View style={[styles.node, anim]}>
    <Tile icon="Plus" lit={lit} face={app.kind === 'other' ? undefined : <AppLogo kind={app.kind} size={36} />} />
    <Animated.Text numberOfLines={1} maxFontSizeMultiplier={1.1} style={[styles.under, { color: c.text, width: label, left: (TILE - label) / 2 }, nameUnder]}>{outsideAppName(app)}</Animated.Text>
    {lit ? <Animated.View style={[styles.beside, { width: Math.max(80, middle - TILE - 6) }, nameBeside]}>
      <Text numberOfLines={1} maxFontSizeMultiplier={1.2} style={[styles.besideName, { color: c.text }]}>{name}</Text>
      <Text numberOfLines={1} maxFontSizeMultiplier={1.2} style={[styles.besideStatus, { color: badge && moving ? theme.tokens.status.success : c.accentText }]}>{status}</Text>
    </Animated.View> : null}
    {badge ? <NodeBadge kind="ok" delay={50} ring={ring} /> : null}
  </Animated.View>;
}

/** O que o app passa a alcançar: acende quando a chave chega. */
function AbilityNode({ ability, x, index, width, on, sent, ring }: { ability: Ability; x: number; index: number; width: number; on: boolean; sent: boolean; ring: string }) {
  const c = useSettingsColors();
  const size = fit(ABILITIES.length, width);
  const label = labelWidth(ABILITIES.length, width, size);
  const shown = useTo(on ? 1 : 0, 500, 350 + index * 70, EXPO);
  const landing = (abilityStart(index) + ABILITY_TRIP) / 1000;
  const time = usePulse(sent ? 1 : 0, landing + 0.8);
  const anim = useAnimatedStyle(() => ({
    opacity: shown.value,
    transform: [{ translateX: x }, { translateY: RECEIVER_Y + (1 - shown.value) * 12 }, { scale: size * mix(0.9, 1, shown.value) * (1 + 0.1 * bump((time.value - landing) / 0.34)) }],
  }));
  const flash = useAnimatedStyle(() => ({ opacity: 0.55 * bump((time.value - landing) / 0.6) }));
  return <Animated.View style={[styles.node, anim]}>
    <Tile icon={ability.icon} lit={false}><Animated.View style={[StyleSheet.absoluteFill, flash]}><TileLight /></Animated.View></Tile>
    <Text numberOfLines={1} maxFontSizeMultiplier={1.1} style={[styles.under, { color: c.text, width: label, left: (TILE - label) / 2 }]}>{ability.name()}</Text>
    {sent ? <NodeBadge kind="ok" delay={abilityStart(index) + ABILITY_TRIP} ring={ring} /> : null}
  </Animated.View>;
}

const styles = StyleSheet.create((theme) => ({
  layer: { position: 'absolute', top: 0, left: 0, overflow: 'visible' },
  node: { position: 'absolute', left: -TILE / 2, top: -TILE / 2, width: TILE, height: TILE },
  under: { position: 'absolute', top: TILE + 8, textAlign: 'center', fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  beside: { position: 'absolute', top: 7, left: TILE + 11 },
  besideName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  besideStatus: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
}));
