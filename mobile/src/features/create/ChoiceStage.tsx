import { useContext, useEffect, useState, type ComponentProps, type ReactNode } from 'react';
import { Pressable, Text, View, useWindowDimensions } from 'react-native';
import Animated, { Easing, FadeOut, useAnimatedProps, useAnimatedStyle, useDerivedValue, useReducedMotion, type SharedValue } from 'react-native-reanimated';
import Svg, { Path } from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { joinList } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { misturar } from '../../theme/paleta';
import { Icon, type IconName } from '../../ui/Icon';
import { ProviderGlyph, providerColor } from '../../ui/ProviderGlyph';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useSettingsColors } from '../config/colors';
import {
  AnimatedPath, arc, bump, clamp, DASH, flow, IN_OUT, lengthOf, mix, OUT, Packet, pathOf, pointAt, SETTLE, TILE, TileBack, TileLight, useClock, usePacketLook, usePulse, useTo, WHOLE,
  type Curve, type Point,
} from '../mainMachine/Stage';

// Os palcos de máquina, conta, pasta e onde trabalhar, com as peças do palco da sincronização. Medidas e curvas do mock aprovado; a viagem
// até a máquina é mais curta que a do mock, porque a folha fecha sozinha em seguida.

export const HEIGHT = 144;
const NODE_Y = 74;
const NODE_SIZE = 50 / TILE;
const ACCOUNT_SIZE = 46 / TILE;
const ICON = 25;
/** Do centro de cada quadrado até a ponta do arco. */
const REACH = 33;
const NAME_TOP = TILE / 2 + 34;
// A largura de antes da medida, para o palco não nascer vazio.
const MAX_WIDTH = 640;

/** O que vai dentro do quadrado, apagado e aceso. */
export type StageGlyph = (lit: boolean) => ReactNode;

/** `live`: o palco tem quadrados que se tocam; os outros são só desenho. */
function StageFrame({ live = false, children }: { live?: boolean; children: (width: number) => ReactNode }) {
  const { width: screen } = useWindowDimensions();
  const [width, setWidth] = useState(0);
  return <View style={styles.stage} onLayout={(event) => setWidth(event.nativeEvent.layout.width)} pointerEvents={live ? 'box-none' : 'none'}
    accessibilityElementsHidden={!live} importantForAccessibility={live ? 'auto' : 'no-hide-descendants'}>{children(width || Math.min(screen, MAX_WIDTH))}</View>;
}

function useStageClock() {
  const still = useReducedMotion();
  const away = useContext(WorkingMarkPaused);
  return useClock(!still && !away);
}

function StageIcon({ name, lit }: { name: IconName; lit: boolean }) {
  const { theme } = useUnistyles();
  return <Icon name={name} size={ICON} color={lit ? theme.ink.onAction : theme.tokens.text.primary} />;
}
const iconGlyph = (name: IconName): StageGlyph => (lit) => <StageIcon name={name} lit={lit} />;

function StageNode({ style, exiting, light, glyph, name, nameWidth, size = NODE_SIZE, press, children }: {
  style: ComponentProps<typeof Animated.View>['style']; exiting?: ComponentProps<typeof Animated.View>['exiting']; light: SharedValue<number>; glyph: StageGlyph;
  name: string; nameWidth: number; size?: number; press?: { label: string; onPress: () => void }; children?: ReactNode;
}) {
  const { theme } = useUnistyles();
  const lit = useAnimatedStyle(() => ({ opacity: clamp(light.value) }));
  return <Animated.View exiting={exiting} style={[styles.node, style]}>
    {children}
    <View style={[styles.node, styles.inside, { transform: [{ scale: size }] }]}>
      <TileBack />
      <View style={styles.glyph}>{glyph(false)}</View>
      <Animated.View style={[StyleSheet.absoluteFill, lit]}><TileLight /><View style={styles.glyph}>{glyph(true)}</View></Animated.View>
    </View>
    <Text numberOfLines={1} accessibilityElementsHidden={!!press} importantForAccessibility={press ? 'no' : 'auto'}
      style={[styles.name, { width: nameWidth, left: (TILE - nameWidth) / 2 }]}>{name}</Text>
    {press ? <Pressable onPress={press.onPress} accessibilityRole="button" accessibilityLabel={press.label} hitSlop={6}
      style={({ pressed }) => [styles.press, pressed && { backgroundColor: theme.tokens.fillSubtle }]} /> : null}
  </Animated.View>;
}

/** O arco cheio de quem está escolhida; pontilhado enquanto espera. `drawn`: já nasce desenhado. */
function StageWire({ curve, on, lead, drawMs, drawn = false, dotted = true, clock }: {
  curve: Curve; on: boolean; lead: number; drawMs: number; drawn?: boolean; dotted?: boolean; clock: SharedValue<number>;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const d = pathOf(curve);
  const length = lengthOf(curve);
  const seen = useTo(1, 400, 400);
  const draw = useTo(on ? 1 : 0, on ? drawMs : 200, lead, IN_OUT, drawn ? 1 : 0);
  const dots = useAnimatedProps(() => ({ strokeDashoffset: flow(clock.value), strokeOpacity: 0.55 * seen.value * (1 - draw.value) }));
  const solid = useAnimatedProps(() => ({ strokeDashoffset: WHOLE - length * draw.value, strokeOpacity: draw.value > 0.002 ? 1 : 0 }));
  return <>
    {dotted ? <AnimatedPath d={d} stroke={c.accentText} strokeWidth={1.7} strokeDasharray={DASH} animatedProps={dots} /> : null}
    <AnimatedPath d={d} stroke={theme.tokens.accent.base} strokeWidth={2.7} strokeDasharray={[WHOLE, WHOLE]} animatedProps={solid} />
  </>;
}

// ---- Máquina ----

export interface StageStop { id: string; name: string; icon: IconName; off?: boolean }

/** Os lados do palco. Com mais de duas, a que valia ao abrir fica de um lado e, do outro, a tocada depois ou as restantes juntas,
 *  como no palco da sincronização. */
export function stageSides(machines: readonly StageStop[], home: string, guest: string | null): StageStop[] {
  if (machines.length <= 2) return [...machines];
  const first = machines.find(({ id }) => id === home) ?? machines[0];
  const rest = machines.filter((one) => one !== first);
  return [first, rest.find(({ id }) => id === guest) ?? { id: '', name: joinList(rest.map(({ name }) => name)), icon: 'Layers' }];
}

const WIRE_MS = 320;
const FLIGHT = { delay: 90, duration: 560 };
/** O pacote encosta na máquina: 0,8 da viagem. */
const LAND_MS = FLIGHT.delay + FLIGHT.duration * 0.8;
/** Até a máquina acender; depois disto a folha fecha. */
export const MACHINE_TRIP_MS = 720;

export function MachineStage({ machines, active }: { machines: readonly StageStop[]; active: string }) {
  const [home] = useState(active);
  const [guest, setGuest] = useState<string | null>(null);
  if (active !== home && active !== guest) setGuest(active);
  const [sent, setSent] = useState({ to: active, trip: 0 });
  if (active !== sent.to) setSent({ to: active, trip: sent.trip + 1 });
  const sides = stageSides(machines, home, guest);
  return <StageFrame>{(width) => <MachineScene sides={sides} active={active} trip={sent.trip} width={width} />}</StageFrame>;
}

function MachineScene({ sides, active, trip, width }: { sides: StageStop[]; active: string; trip: number; width: number }) {
  const still = useReducedMotion();
  const clock = useStageClock();
  const alone = sides.length < 2;
  const hub = { x: width * (alone ? 0.7 : 0.5), y: NODE_Y };
  const spots = sides.map((_, index): Point => ({ x: width * (alone ? 0.3 : index ? 0.8 : 0.2), y: NODE_Y }));
  const curves = spots.map((spot) => arc(hub, spot, REACH));
  const picked = sides.findIndex(({ id }) => id === active);
  const gap = width * (alone ? 0.4 : 0.3) - 6;
  return <>
    <Svg width={width} height={HEIGHT} style={styles.layer} fill="none" strokeLinecap="round">
      {sides.map((side, index) => <StageWire key={index} curve={curves[index]} on={index === picked} lead={trip ? 0 : 400} drawMs={trip ? WIRE_MS : 500} clock={clock} />)}
    </Svg>
    <MachineNode at={hub} name={m.new_chat_machine_node()} icon="MessageSquare" order={0} trip={trip} leaves gap={gap} clock={clock} />
    {sides.map((side, index) => <MachineNode key={index} at={spots[index]} name={side.name} icon={side.icon} off={side.off} lit={index === picked} order={index + 1}
      trip={trip} gap={gap} clock={clock} />)}
    {trip && !still && picked >= 0 ? <Packet key={trip} icon="MessageSquare" curve={curves[picked]} delay={FLIGHT.delay} short={false} duration={FLIGHT.duration} /> : null}
  </>;
}

/** `leaves`: é de onde o pacote sai. */
function MachineNode({ at, name, icon, lit = false, off = false, leaves = false, order, trip, gap, clock }: {
  at: Point; name: string; icon: IconName; lit?: boolean; off?: boolean; leaves?: boolean; order: number; trip: number; gap: number; clock: SharedValue<number>;
}) {
  const intro = useTo(1, 500, 200 + order * 80);
  const light = useTo(lit ? 1 : 0, lit ? 200 : 250, trip ? LAND_MS : 0, OUT, lit ? 1 : 0);
  const faded = useTo(trip && !lit && !leaves ? 1 : 0, 250);
  const beat = usePulse(leaves || lit ? trip : 0, 1);
  const base = off ? 0.62 : 1;
  const anim = useAnimatedStyle(() => {
    const n = intro.value;
    const pulse = leaves ? -0.05 * bump((beat.value - 0.06) / 0.26) : 0.1 * bump((beat.value - LAND_MS / 1000) / 0.3);
    return {
      opacity: n * base * (1 - 0.3 * faded.value),
      transform: [{ translateX: at.x }, { translateY: at.y + (1 - n) * 10 + (leaves ? 0 : Math.sin(clock.value * 1.8 + order * 1.4) * 1.6 * (1 - light.value)) }, { scale: 1 + pulse }],
    };
  });
  return <StageNode style={anim} light={light} glyph={iconGlyph(icon)} name={name} nameWidth={gap} />;
}

// ---- Conta ----

export interface StageAccount {
  id: string;
  glyph: StageGlyph;
  /** Quanto da semana já foi usado; `null` sem leitura. */
  week: number | null;
  color: string;
}

// ponytail: mais que isto não cabe na largura do celular; as outras aparecem só na lista.
const MAX_ACCOUNTS = 8;
const RING = 'M22 2H42A20 20 0 0 1 62 22V42A20 20 0 0 1 42 62H22A20 20 0 0 1 2 42V22A20 20 0 0 1 22 2';
const RING_LENGTH = 80 + 40 * Math.PI;
/** Até a conta acender; depois disto a folha fecha. */
export const ACCOUNT_LIGHT_MS = 450;
/** O uso enche ao abrir, no anel e na barrinha da linha. */
export const fillDelay = (order: number) => 500 + Math.min(order, MAX_ACCOUNTS) * 100;
export const FILL_MS = 1100;

export function AccountStage({ accounts: all, active }: { accounts: readonly StageAccount[]; active: string }) {
  const chosen = all.find(({ id }) => id === active);
  const kept = all.length > MAX_ACCOUNTS ? all.filter((one) => one !== chosen).slice(0, MAX_ACCOUNTS - (chosen ? 1 : 0)) : null;
  const accounts = kept ? all.filter((one) => one === chosen || kept.includes(one)) : all;
  return <StageFrame>{(width) => {
    const gap = Math.min(0.23, 0.92 / accounts.length) * width;
    return accounts.map((account, index) => <AccountNode key={account.id} account={account} order={index} lit={account.id === active}
      x={width / 2 + (index - (accounts.length - 1) / 2) * gap} size={Math.min(1, gap / 80)} />);
  }}</StageFrame>;
}

function AccountNode({ account: { glyph, week, color }, order, lit, x, size }: { account: StageAccount; order: number; lit: boolean; x: number; size: number }) {
  const { theme } = useUnistyles();
  const intro = useTo(1, 500, 250 + order * 90);
  const light = useTo(lit ? 1 : 0, 350, 0, OUT, lit ? 1 : 0);
  const fill = useTo(1, FILL_MS, fillDelay(order), IN_OUT);
  const [picks, setPicks] = useState(0);
  const [was, setWas] = useState(lit);
  if (lit !== was) { setWas(lit); if (lit) setPicks(picks + 1); }
  const beat = usePulse(picks, 0.5);
  const read = week !== null;
  const part = clamp((week ?? 0) / 100);
  const base = read ? 1 : 0.65;
  const anim = useAnimatedStyle(() => {
    const n = intro.value;
    return {
      opacity: n * Math.max(base, light.value),
      transform: [{ translateX: x }, { translateY: NODE_Y - 2 + (1 - n) * 10 }, { scale: size * (1 + 0.08 * light.value) * (1 + 0.07 * bump((beat.value - 0.04) / 0.34)) }],
    };
  });
  const progress = useAnimatedProps(() => ({ strokeDashoffset: RING_LENGTH * (1 - part * fill.value), strokeOpacity: part * fill.value > 0.002 ? 1 : 0 }));
  return <StageNode style={anim} light={light} glyph={glyph} size={ACCOUNT_SIZE} name={read ? `${Math.round(week)}%` : '—'} nameWidth={70}>
    <Svg width={64} height={64} viewBox="0 0 64 64" fill="none" strokeLinecap="round" style={styles.ring}>
      <Path d={RING} stroke={misturar(theme.tokens.bg.elevated, theme.tokens.text.primary, 0.12)} strokeWidth={3} strokeDasharray={read ? undefined : [3, 7]} />
      {read ? <AnimatedPath d={RING} stroke={color} strokeWidth={3.4} strokeDasharray={[RING_LENGTH, RING_LENGTH]} animatedProps={progress} /> : null}
    </Svg>
  </StageNode>;
}

// ---- Pasta ----

export interface PathCrumb { label: string; path: string; git?: boolean }
/** Um quadrado do caminho. `back`: a pasta a que o toque volta; a máquina e a pasta aberta não têm. */
export interface PathStop { key: string; name: string; icon: IconName; back?: { name: string; path: string } }

const MAX_STOPS = 4;

/** A máquina, a raiz e as pastas até a aberta. As do meio que não cabem viram um "…", que volta à pasta de cima da aberta. */
export function pathStops(machine: { name: string; icon: IconName }, crumbs: readonly PathCrumb[]): PathStop[] {
  const stops: PathStop[] = [
    { key: 'machine', ...machine },
    ...crumbs.map(({ label, path, git }, index) => ({ key: path, name: label, icon: git ? 'GitBranch' : 'Folder', back: index < crumbs.length - 1 ? { name: label, path } : undefined } satisfies PathStop)),
  ];
  if (stops.length <= MAX_STOPS) return stops;
  return [stops[0], stops[1], { key: 'more', name: '', icon: 'Ellipsis', back: stops[stops.length - 2].back }, stops[stops.length - 1]];
}

/** Onde fica cada quadrado, em fração da largura, conforme quantos são. */
const STOP_SPOTS = [[], [0.5], [0.3, 0.7], [0.2, 0.5, 0.8], [0.125, 0.37, 0.61, 0.838]];

/** O centro do quadrado e a largura do nome dele, que não encosta no vizinho nem passa da borda. */
export function stopPlace(count: number, index: number): { at: number; room: number } {
  const spots = STOP_SPOTS[count];
  const at = spots[index];
  return { at, room: Math.min(2 * at, 2 * (1 - at), at - (spots[index - 1] ?? -1), (spots[index + 1] ?? 2) - at) };
}

const REFLOW_MS = 700;
/** Até a pasta escolhida acender no caminho; depois disto a folha fecha. */
export const FOLDER_PICK_MS = 850;

export function FolderStage({ stops, onBack }: { stops: readonly PathStop[]; onBack: (path: string) => void }) {
  return <StageFrame live>{(width) => <FolderScene stops={stops} width={width} onBack={onBack} />}</StageFrame>;
}

function FolderScene({ stops, width, onBack }: { stops: readonly PathStop[]; width: number; onBack: (path: string) => void }) {
  const clock = useStageClock();
  // Os quadrados da abertura entram em fila; os que vêm depois brotam com a mola.
  const [opened, setOpened] = useState(false);
  useEffect(() => setOpened(true), []);
  const places = stops.map((_, index) => stopPlace(stops.length, index));
  return <>
    {stops.map(({ key }, index) => index ? <PathWire key={key} from={places[index - 1].at} to={places[index].at} width={width} added={opened} /> : null)}
    {stops.map((stop, index) => <PathNode key={stop.key} stop={stop} at={places[index].at} width={width} nameWidth={Math.max(0, places[index].room * width - 8)} order={index}
      lit={index > 0 && index === stops.length - 1} added={opened} clock={clock} onBack={onBack} />)}
  </>;
}

function PathWire({ from, to, width, added }: { from: number; to: number; width: number; added: boolean }) {
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const [late] = useState(added);
  const start = useTo(from, REFLOW_MS, 0, IN_OUT, from);
  const end = useTo(to, REFLOW_MS, 0, IN_OUT, to);
  const draw = useTo(1, late ? 450 : 500, late ? 350 : 400, IN_OUT);
  const props = useAnimatedProps(() => {
    const curve = arc({ x: start.value * width, y: NODE_Y }, { x: end.value * width, y: NODE_Y }, REACH);
    return { d: pathOf(curve), strokeDashoffset: WHOLE - lengthOf(curve) * draw.value, strokeOpacity: draw.value > 0.002 ? 1 : 0 };
  });
  return <Animated.View exiting={still ? undefined : FadeOut.duration(200)} pointerEvents="none" style={styles.layer}>
    <Svg width={width} height={HEIGHT} fill="none" strokeLinecap="round">
      <AnimatedPath stroke={theme.tokens.accent.base} strokeWidth={2.7} strokeDasharray={[WHOLE, WHOLE]} animatedProps={props} />
    </Svg>
  </Animated.View>;
}

function PathNode({ stop: { name, icon, back }, at, width, nameWidth, order, lit, added, clock, onBack }: {
  stop: PathStop; at: number; width: number; nameWidth: number; order: number; lit: boolean; added: boolean; clock: SharedValue<number>; onBack: (path: string) => void;
}) {
  const still = useReducedMotion();
  const [late] = useState(added);
  // Ao voltar, a pasta que já esteve acesa acende na hora; a nova espera o arco chegar.
  const [passed, setPassed] = useState(false);
  if (!lit && !passed) setPassed(true);
  const x = useTo(at, REFLOW_MS, 0, IN_OUT, at);
  const pop = useTo(1, late ? 600 : 500, late ? 300 : 200 + order * 100, late ? SETTLE : OUT);
  const light = useTo(lit ? 1 : 0, 300, passed ? 150 : 550, OUT);
  const anim = useAnimatedStyle(() => {
    const p = pop.value;
    return {
      opacity: clamp(late ? p * 2 : p),
      transform: [{ translateX: x.value * width }, { translateY: NODE_Y + (late ? 0 : (1 - p) * 10) + Math.sin(clock.value * 1.8 + order * 1.4) * 1.3 }, { scale: late ? 0.6 + 0.4 * p : 1 }],
    };
  });
  return <StageNode style={anim} exiting={still ? undefined : FadeOut.duration(200)} light={light} glyph={iconGlyph(icon)} name={name} nameWidth={nameWidth}
    press={back ? { label: m.native_create_open({ nome: back.name }), onPress: () => onBack(back.path) } : undefined} />;
}

// ---- Onde trabalhar ----

export type WherePlace = 'here' | 'copy' | 'existing';

/** `from`: onde o agente estava quando o palco saiu da tela, para ele partir de lá. */
export function WhereStage(props: { provider: string; place: WherePlace; from: WherePlace; copyName: string; base: string }) {
  return <StageFrame>{(width) => <WhereScene {...props} width={width} />}</StageFrame>;
}

function WhereScene({ provider, place, from, copyName, base, width }: { provider: string; place: WherePlace; from: WherePlace; copyName: string; base: string; width: number }) {
  const clock = useStageClock();
  const look = usePacketLook();
  const away = place !== 'here';
  const target = away ? 1 : 0;
  const start = from === 'here' ? 0 : 1;
  const intro = useTo(1, 500, 250);
  const agent = useTo(1, 450, 500, SETTLE);
  const move = useTo(target, away ? 600 : 450, 50, IN_OUT, start);
  const pop = useTo(target, away ? 700 : 200, 300, away ? SETTLE : OUT, start);
  // Reta: quem curva a viagem é o próprio voo.
  const fly = useTo(target, away ? 750 : 450, 700, Easing.linear, start);
  const tag = useTo(base && away ? 1 : 0, 300, 1350, OUT, base ? start : 0);
  const middle = width / 2, left = width * 0.27, right = width * 0.73;
  const curve = arc({ x: left, y: NODE_Y }, { x: right, y: NODE_Y }, REACH);
  const room = right - left - 2 * REACH + 8;
  const hereLight = useDerivedValue(() => 1 - clamp(fly.value * 3));
  const thereLight = useDerivedValue(() => clamp((fly.value - 0.8) * 5));
  const here = useAnimatedStyle(() => ({
    opacity: intro.value * (1 - 0.25 * fly.value),
    transform: [{ translateX: mix(middle, left, move.value) }, { translateY: NODE_Y }, { scale: 1 - 0.05 * bump(fly.value / 0.35) }],
  }));
  const there = useAnimatedStyle(() => ({
    opacity: clamp(pop.value * 2),
    transform: [{ translateX: right }, { translateY: NODE_Y }, { scale: (0.6 + 0.4 * pop.value) * (1 + 0.09 * bump((fly.value - 0.8) / 0.2)) }],
  }));
  const courier = useAnimatedStyle(() => {
    const at = fly.value;
    const float = Math.sin(clock.value * 2.2) * 1.5;
    let x = mix(middle, left, move.value) + 21, y = NODE_Y - 25 + float;
    if (at >= 1) x = right + 21;
    else if (at > 0) {
      const e = IN_OUT(at);
      const lift = Math.sin(Math.PI * e);
      x = mix(x, right + 21, e);
      y = mix(NODE_Y - 25, pointAt(curve, e).y - 8, lift) - 10 * lift;
    }
    return { opacity: clamp(agent.value * 2), transform: [{ translateX: x }, { translateY: y }, { scale: agent.value }] };
  });
  const label = useAnimatedStyle(() => ({ opacity: tag.value }));
  return <>
    <Svg width={width} height={HEIGHT} style={styles.layer} fill="none" strokeLinecap="round">
      <StageWire curve={curve} on={away} lead={400} drawMs={500} drawn={from !== 'here'} dotted={false} clock={clock} />
    </Svg>
    <StageNode style={here} light={hereLight} glyph={iconGlyph('Folder')} name={m.new_chat_where_node_folder()} nameWidth={left * 2 - 8} />
    <StageNode style={there} light={thereLight} glyph={iconGlyph(place === 'existing' ? 'Layers' : 'Copy')} name={copyName} nameWidth={left * 2 - 8} />
    <Animated.View style={[styles.tagSpot, { left: middle - room / 2, width: room }, label]}><BranchTag text={base} /></Animated.View>
    {/* O quadrado é claro nos dois temas: a cor do agente é a do tema claro. */}
    <Animated.View style={[styles.courier, look, courier]}><ProviderGlyph provider={provider} size={17} inline color={providerColor(provider, false)} /></Animated.View>
  </>;
}

/** Ao voltar para a pasta, a etiqueta some ainda com o nome que tinha. */
function BranchTag({ text }: { text: string }) {
  const c = useSettingsColors();
  const [shown, setShown] = useState(text);
  useEffect(() => { if (text) setShown(text); }, [text]);
  return <View style={[styles.tag, { backgroundColor: c.accentDim }]}><Text numberOfLines={1} style={[styles.tagText, { color: c.accentText }]}>{text || shown}</Text></View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: { height: HEIGHT, alignSelf: 'stretch' },
  layer: { position: 'absolute', top: 0, left: 0, overflow: 'visible' },
  node: { position: 'absolute', left: -TILE / 2, top: -TILE / 2, width: TILE, height: TILE },
  inside: { left: 0, top: 0 },
  press: { position: 'absolute', top: 0, right: 0, bottom: 0, left: 0, borderRadius: theme.base.radius.lg },
  glyph: { position: 'absolute', top: 0, right: 0, bottom: 0, left: 0, alignItems: 'center', justifyContent: 'center' },
  name: { position: 'absolute', top: NAME_TOP, textAlign: 'center', fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary, fontVariant: ['tabular-nums'] },
  ring: { position: 'absolute', left: TILE / 2 - 32, top: TILE / 2 - 32, overflow: 'visible' },
  courier: { position: 'absolute', left: -14, top: -14, width: 28, height: 28, borderRadius: theme.base.radius.sm, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  tagSpot: { position: 'absolute', top: NODE_Y + 4, alignItems: 'center' },
  tag: { maxWidth: '100%', paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full },
  tagText: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold },
}));
