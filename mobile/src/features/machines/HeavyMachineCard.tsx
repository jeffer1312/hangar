import { useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Animated as NativeAnimated, Pressable, Text, View, type StyleProp, type ViewStyle } from 'react-native';
import Animated, { FadeIn, interpolateColor, useAnimatedStyle, useReducedMotion } from 'react-native-reanimated';
import Svg, { Circle } from 'react-native-svg';
import * as Clipboard from 'expo-clipboard';
import { LinearGradient } from 'expo-linear-gradient';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { HEAVY_ROLES, heavyElapsed, heavyIdleText, heavyMemoryPct, heavyOutText, heavyRoleName, heavyRoleText, heavyShortDisk, intlLocale,
  type HeavyMachine, type HeavyOut, type HeavyRole, type HeavyRun } from '@hangar/core';
import { useSettingsColors, withAlpha } from '../config/colors';
import { IN_OUT, OUT, useAccentRamp, useTo } from '../mainMachine/Stage';
import { superficie } from '../../theme/superficie';
import { haptic } from '../../ui/haptics';
import { Icon, type IconName } from '../../ui/Icon';
import { FADE_OUT, SLIDE } from '../../ui/motion';
import { useOnScreen } from '../../ui/onScreen';
import { toast } from '../../ui/Toast';
import { loopCurve, useNativeLoop } from '../../ui/useNativeLoop';
import { useNow } from '../../ui/useNow';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import * as m from '@hangar/core/src/paraglide/messages';

// A faixa da escolha tem uns 40: o toque completa os 44.
const HIT = { top: 5, bottom: 5 };
// Tempos e proporções do mock aprovado da página.
const TURN_MS = 1200;
const SLIDE_MS = 320;
const BAR_MS = 600;
const COPIED_MS = 2000;
/** Quanto da faixa cada escolha ocupa: a mais longa não cabe num terço. */
const SHARE: Record<HeavyRole, number> = { off: 1, help: 0.8, sandbox: 1.42 };
const SHARES = HEAVY_ROLES.reduce((sum, role) => sum + SHARE[role], 0);
const SPOT = Object.fromEntries(HEAVY_ROLES.map((role, index) => [role, {
  left: (100 * HEAVY_ROLES.slice(0, index).reduce((sum, one) => sum + SHARE[one], 0)) / SHARES, width: (100 * SHARE[role]) / SHARES,
}])) as Record<HeavyRole, { left: number; width: number }>;

const clock = (seconds: number) => new Date(seconds * 1000).toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' });

// ---- Peças ----

function Ring({ size = 16 }: { size?: number }) {
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const { ref, onLayout, visible } = useOnScreen(!reduced && !paused);
  const turn = useNativeLoop(!reduced && !paused && visible, TURN_MS);
  const spin = useMemo(() => ({ transform: [{ rotate: loopCurve(turn, (t) => `${t * 360}deg`, 1) }] }), [turn]);
  return <View ref={ref} onLayout={onLayout} collapsable={false} pointerEvents="none" style={{ width: size, height: size }}>
    <NativeAnimated.View style={spin}>
      <Svg width={size} height={size} viewBox="0 0 24 24">
        <Circle cx={12} cy={12} r={9} fill="none" stroke={c.accent} strokeWidth={3.4} strokeLinecap="round" strokeDasharray={[36, 60]} />
      </Svg>
    </NativeAnimated.View>
  </View>;
}

/** O segundo que passa redesenha só ele. */
function RunClock({ startedAt }: { startedAt: number }) {
  const c = useSettingsColors();
  const now = useNow(!useContext(WorkingMarkPaused));
  return <Text style={[styles.clock, { color: c.accentText }]}>{heavyElapsed(startedAt, now / 1000)}</Text>;
}

function RunTime({ run }: { run: HeavyRun }) {
  const still = useReducedMotion();
  return <Animated.View entering={still ? undefined : FadeIn.duration(350)} style={styles.time}><Ring /><RunClock startedAt={run.started_at} /></Animated.View>;
}

function RunText({ run, from }: { run: HeavyRun; from: string }) {
  const c = useSettingsColors();
  return <Text numberOfLines={2} style={[styles.state, { color: c.muted }]}>
    <Text style={[styles.command, { color: c.accentText }]}>{run.command}</Text>{` ${m.heavy_from({ machine: from })}`}
  </Text>;
}

function Tile({ icon, dot, small = false }: { icon: IconName; dot?: string; small?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={[styles.tile, small && styles.tileSmall, { backgroundColor: c.inset }]}>
    <Icon name={icon} size={small ? 18 : 20} color={small ? c.muted : c.text} />
    {dot ? <View style={[styles.dot, { backgroundColor: dot, borderColor: theme.tokens.bg.surface }]} /> : null}
  </View>;
}

function LoadBar({ label, pct }: { label: string; pct: number | null }) {
  const c = useSettingsColors();
  const shown = pct === null ? null : Math.round(Math.min(100, Math.max(0, pct)));
  const share = (shown ?? 0) / 100;
  const fill = useTo(share, BAR_MS, 0, OUT, share);
  const bar = useAnimatedStyle(() => ({ transform: [{ scaleX: fill.value }] }));
  const text = shown === null ? '–' : `${shown}%`;
  return <View accessible accessibilityRole="progressbar" accessibilityLabel={label} accessibilityValue={{ text }} style={styles.load}>
    <Text style={[styles.loadText, { color: c.muted }]}>{label}</Text>
    <View style={[styles.track, { backgroundColor: c.borderStrong }]}><Animated.View style={[styles.fill, { backgroundColor: c.accent }, bar]} /></View>
    <Text style={[styles.loadText, styles.pct, { color: c.text }]}>{text}</Text>
  </View>;
}

function RoleOption({ role, on, busy, onPress }: { role: HeavyRole; on: boolean; busy: boolean; onPress: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const mark = useTo(on ? 1 : 0, SLIDE_MS, 0, IN_OUT, on ? 1 : 0);
  const idle = c.muted;
  const lit = role === 'off' ? c.text : theme.ink.onAction;
  const tint = useAnimatedStyle(() => ({ color: interpolateColor(mark.value, [0, 1], [idle, lit]) }));
  return <Pressable onPress={onPress} disabled={busy} hitSlop={HIT} accessibilityRole="radio" accessibilityLabel={heavyRoleName(role)} accessibilityHint={heavyRoleText(role)}
    accessibilityState={{ selected: on, checked: on, disabled: busy }} style={({ pressed }) => [styles.option, { flex: SHARE[role] }, pressed && styles.pressed]}>
    <Animated.Text numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.8} style={[styles.optionText, tint]}>{heavyRoleName(role)}</Animated.Text>
  </Pressable>;
}

/** A escolha da máquina: o fundo desliza até ela e acende quando ela ajuda. */
function RoleSwitch({ name, role, busy, onChoose }: { name: string; role: HeavyRole; busy: boolean; onChoose: (role: HeavyRole) => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const ramp = useAccentRamp();
  const spot = SPOT[role];
  const left = useTo(spot.left, SLIDE_MS, 0, IN_OUT, spot.left);
  const width = useTo(spot.width, SLIDE_MS, 0, IN_OUT, spot.width);
  const helps = useTo(role === 'off' ? 0 : 1, SLIDE_MS, 0, IN_OUT, role === 'off' ? 0 : 1);
  const thumb = useAnimatedStyle(() => ({ left: `${left.value}%` as const, width: `${width.value}%` as const }));
  const glow = useAnimatedStyle(() => ({ opacity: helps.value }));
  return <View accessibilityRole="radiogroup" accessibilityLabel={name} accessibilityState={{ busy }} style={[styles.switch, { backgroundColor: c.inset, borderColor: c.border }]}>
    <View style={styles.options}>
      <Animated.View pointerEvents="none" style={[styles.thumb, { backgroundColor: theme.tokens.border.strong }, thumb]}>
        <Animated.View style={[StyleSheet.absoluteFill, glow]}><LinearGradient colors={ramp} style={styles.flex} /></Animated.View>
      </Animated.View>
      {HEAVY_ROLES.map((one) => <RoleOption key={one} role={one} on={one === role} busy={busy} onPress={() => { if (one !== role) { haptic.selection(); onChoose(one); } }} />)}
    </View>
  </View>;
}

/** Botão pequeno de dentro de um aviso ou de uma linha. `name`: a máquina, para quem ouve a tela saber de qual ele é. */
function SmallButton({ label, name, busy = false, onPress }: { label: string; name: string; busy?: boolean; onPress: () => void }) {
  const c = useSettingsColors();
  return <Pressable accessibilityRole="button" accessibilityLabel={`${label}, ${name}`} accessibilityState={{ disabled: busy, busy }} disabled={busy} hitSlop={6} onPress={onPress}
    style={({ pressed }) => [styles.small, { backgroundColor: c.accentDim }, pressed && styles.pressed]}>
    {busy ? <Ring size={14} /> : null}
    <Text style={[styles.smallText, { color: c.accentText }]}>{label}</Text>
  </Pressable>;
}

function CardNotice({ icon, color, title, body, alert = false, children }: { icon: IconName; color: string; title: string; body: string; alert?: boolean; children?: ReactNode }) {
  const c = useSettingsColors();
  return <View style={[styles.notice, { backgroundColor: withAlpha(color, 0.11, c.inset), borderColor: withAlpha(color, 0.25) }]}>
    <Icon name={icon} size={19} color={color} />
    <View accessibilityRole={alert ? 'alert' : undefined} accessibilityLiveRegion="polite" style={styles.texts}>
      <Text style={[styles.noticeTitle, { color: c.text }]}>{title}</Text>
      <Text style={[styles.hint, { color: c.muted }]}>{body}</Text>
    </View>
    {children}
  </View>;
}

/** O comando que libera a instalação, rodado uma vez na própria máquina. */
function Unlock({ name, command, wide }: { name: string; command: string; wide: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const copy = async () => {
    try { await Clipboard.setStringAsync(command); } catch { toast.erro(m.integrations_copy_failed()); return; }
    haptic.success();
    setCopied(true);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setCopied(false), COPIED_MS);
  };
  const label = copied ? m.heavy_copied() : m.heavy_copy();
  const color = copied ? theme.tokens.status.success : c.accentText;
  return <View style={[styles.unlock, { backgroundColor: c.inset }]}>
    <View style={styles.line}>
      <Icon name="KeyRound" size={18} color={theme.tokens.status.warning} />
      <Text style={[styles.noticeTitle, { color: c.text }]}>{m.heavy_unlock_title()}</Text>
    </View>
    <Text style={[styles.hint, { color: c.muted }]}>{m.heavy_unlock_body()}</Text>
    <View style={[styles.code, wide && styles.codeWide, { backgroundColor: c.inset, borderColor: c.border }]}>
      <Text selectable style={[styles.codeText, wide && styles.flex, { color: c.text }]}>{command}</Text>
      <Pressable accessibilityRole="button" accessibilityLabel={`${label}, ${name}`} accessibilityLiveRegion="polite" hitSlop={3} onPress={() => { void copy(); }}
        style={({ pressed }) => [styles.copy, wide && styles.copyWide, { backgroundColor: c.accentDim }, pressed && styles.pressed]}>
        <Animated.View key={label} entering={still ? undefined : FadeIn.duration(200)} style={styles.line}>
          <Icon name={copied ? 'Check' : 'Copy'} size={15} color={color} />
          <Text style={[styles.smallText, { color }]}>{label}</Text>
        </Animated.View>
      </Pressable>
    </View>
  </View>;
}

/** Bloco que só existe às vezes: o cartão cresce e encolhe em volta dele. */
function Extra({ children }: { children: ReactNode }) {
  const still = useReducedMotion();
  return <Animated.View entering={still ? undefined : FadeIn.duration(280)} exiting={still ? undefined : FADE_OUT} style={styles.extra}>{children}</Animated.View>;
}

/** `lit`: o contorno aceso de quem está rodando algo. */
function Card({ lit = false, style, children }: { lit?: boolean; style?: StyleProp<ViewStyle>; children: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const light = useTo(lit ? 1 : 0, 350, 0, OUT, lit ? 1 : 0);
  const glow = useAnimatedStyle(() => ({ opacity: light.value }));
  return <Animated.View layout={still ? undefined : SLIDE} style={[styles.card, { backgroundColor: superficie(theme, 0.6) }, style]}>
    <View pointerEvents="none" style={[styles.edge, { borderColor: c.border }]} />
    <Animated.View pointerEvents="none" style={[styles.edge, styles.edgeLit, { borderColor: c.accent, backgroundColor: withAlpha(c.accent, 0.07, 'transparent') }, glow]} />
    {children}
  </Animated.View>;
}

/** A frase do topo, que troca sumindo, e para que serve a página. */
export function HeavyHeading({ title }: { title: string }) {
  const c = useSettingsColors();
  const still = useReducedMotion();
  return <View style={styles.heading}>
    {title ? <View accessibilityLiveRegion="polite">
      <Animated.Text key={title} entering={still ? undefined : FadeIn.duration(250)} accessibilityRole="header" style={[styles.title, { color: c.text }]}>{title}</Animated.Text>
    </View> : null}
    <Text style={[styles.subtitle, { color: c.muted }]}>{m.heavy_subtitle()}</Text>
  </View>;
}

// ---- A máquina que pode ajudar ----

/** Desenha só o que recebe: a página lê as máquinas; a novidade traz a dela. */
export function HeavyMachineCard({ name, icon, machine, choosing, failed, nameOf, onChoose, wide = false, style }: {
  name: string;
  icon: IconName;
  machine: HeavyMachine;
  /** A escolha que está sendo gravada. */
  choosing?: HeavyRole;
  /** A que não gravou. */
  failed?: HeavyRole;
  nameOf: (ident: string) => string;
  onChoose: (role: HeavyRole) => void;
  wide?: boolean;
  style?: StyleProp<ViewStyle>;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const { success, warning, error } = theme.tokens.status;
  // Só a escolha muda na hora: disco e liberação dependem do que a máquina gravar.
  const role = choosing ?? machine.role;
  const short = heavyShortDisk(machine);
  const { running } = machine;
  const only = running.length === 1 ? running[0] : null;
  const fade = still ? undefined : FadeIn.duration(200);
  const idle = heavyIdleText(machine, Date.now() / 1000, clock);
  const legend = choosing === undefined ? heavyRoleText(role) : m.heavy_saving();
  return <Card lit={running.length > 0} style={style}>
    <View style={styles.head}>
      <Tile icon={icon} dot={short ? warning : success} />
      <View style={styles.texts}>
        <Text accessibilityRole="header" style={[styles.name, { color: c.text }]}>{name}</Text>
        {!running.length ? <Animated.Text key={idle} entering={fade} style={[styles.state, { color: c.muted }]}>{idle}</Animated.Text>
          : running.map((run) => <Animated.View key={run.id} entering={fade} style={styles.run}>
            <View style={styles.texts}><RunText run={run} from={nameOf(run.from)} /></View>
            {only ? null : <RunTime run={run} />}
          </Animated.View>)}
      </View>
      {only ? <RunTime key={only.id} run={only} /> : null}
    </View>
    <View style={styles.loads}>
      <LoadBar label={m.heavy_cpu()} pct={machine.cpu_pct} />
      <LoadBar label={m.heavy_memory()} pct={heavyMemoryPct(machine)} />
    </View>
    <RoleSwitch name={name} role={role} busy={choosing !== undefined} onChoose={onChoose} />
    <View accessibilityLiveRegion="polite" style={styles.legend}>
      <Animated.Text key={legend} entering={fade} style={[styles.hint, { color: c.muted }]}>{legend}</Animated.Text>
    </View>
    {failed !== undefined ? <Extra key="failed">
      <CardNotice icon="TriangleAlert" color={error} title={m.heavy_failed_title()} body={m.heavy_failed_body({ role: heavyRoleName(role) })} alert>
        <SmallButton label={m.heavy_retry()} name={name} onPress={() => { haptic.selection(); onChoose(failed); }} />
      </CardNotice>
    </Extra> : null}
    {short ? <Extra key="disk">
      <CardNotice icon="HardDrive" color={warning} title={m.heavy_disk_title({ free: short.free })} body={m.heavy_disk_body({ needed: short.needed })} />
    </Extra> : null}
    {machine.role !== 'sandbox' ? null : machine.packages_ready ? <Extra key="unlocked">
      <View style={styles.line}>
        <Icon name="Check" size={16} color={success} />
        <Text style={[styles.smallText, { color: success }]}>{m.heavy_unlocked()}</Text>
      </View>
    </Extra> : <Extra key="unlock"><Unlock name={name} command={machine.packages_command} wide={wide} /></Extra>}
  </Card>;
}

/** A que ainda não respondeu desde que a página abriu. */
export function HeavyPendingCard({ name, icon, style }: { name: string; icon: IconName; style?: StyleProp<ViewStyle> }) {
  const c = useSettingsColors();
  return <Card style={style}>
    <View style={styles.head}>
      <Tile icon={icon} />
      <View style={styles.texts}>
        <Text accessibilityRole="header" style={[styles.name, { color: c.text }]}>{name}</Text>
        <Text style={[styles.state, { color: c.muted }]}>{m.native_server_loading()}</Text>
      </View>
      <Ring />
    </View>
  </Card>;
}

// ---- As que não podem ajudar agora ----

/** `inLine`: lado a lado, quando a tela é larga e são poucas. */
export function HeavyOutCard({ inLine, children }: { inLine: boolean; children: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={[styles.outs, inLine && styles.outsInLine, { borderColor: c.border, backgroundColor: superficie(theme, 0.4) }]}>{children}</View>;
}

export function HeavyOutRow({ name, icon, out, first, inLine, onRetry, onUpdate }: {
  name: string; icon: IconName; out: HeavyOut; first: boolean; inLine: boolean; onRetry: () => Promise<void>; onUpdate: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { success, warning } = theme.tokens.status;
  const [trying, setTrying] = useState(false);
  const retry = async () => {
    haptic.selection();
    setTrying(true);
    try { await onRetry(); } finally { setTrying(false); }
  };
  const edge = first ? undefined : inLine ? { borderLeftWidth: 1, borderLeftColor: c.border } : { borderTopWidth: 1, borderTopColor: c.border };
  return <View style={[styles.outRow, inLine && styles.flex, edge]}>
    <Tile icon={icon} small dot={out === 'offline' ? c.faint : out === 'outdated' || out === 'failed' ? warning : success} />
    <View style={styles.texts}>
      <Text style={[styles.outName, { color: c.text }]}>{name}</Text>
      <Text style={[styles.hint, { color: c.muted }]}>{heavyOutText(out)}</Text>
    </View>
    {out === 'offline' || out === 'failed' ? <SmallButton label={m.heavy_try()} name={name} busy={trying} onPress={() => { void retry(); }} /> : null}
    {out === 'outdated' ? <SmallButton label={m.heavy_update()} name={name} onPress={onUpdate} /> : null}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  heading: { gap: theme.base.space[0.5], paddingHorizontal: theme.base.space[1] },
  title: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold },
  subtitle: { fontSize: theme.base.text.sm, lineHeight: 20 },
  pressed: { opacity: 0.65 },
  // O corte segura o bloco que entra enquanto o cartão ainda cresce; o contorno fica por dentro para não ser cortado junto.
  card: { padding: theme.base.space[3], borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  edge: { position: 'absolute', top: 0, right: 0, bottom: 0, left: 0, borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous' },
  edgeLit: { borderWidth: 1.5 },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  texts: { flex: 1, minWidth: 0 },
  tile: { width: 40, height: 40, borderRadius: theme.base.radius.md, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  tileSmall: { width: 36, height: 36 },
  dot: { position: 'absolute', right: -3, bottom: -3, width: 12, height: 12, borderWidth: 2, borderRadius: theme.base.radius.full },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  state: { fontSize: theme.base.text.xs, lineHeight: 19 },
  command: { fontFamily: theme.base.fontMono },
  run: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  time: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  clock: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] },
  loads: { flexDirection: 'row', gap: theme.base.space[4], marginVertical: theme.base.space[3] },
  load: { flex: 1, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  loadText: { fontSize: theme.base.text.xxs },
  track: { flex: 1, height: 5, borderRadius: theme.base.radius.full, overflow: 'hidden' },
  fill: { height: '100%', borderRadius: theme.base.radius.full, transformOrigin: 'left' },
  pct: { minWidth: 32, textAlign: 'right', fontWeight: theme.base.weight.medium, fontVariant: ['tabular-nums'] },
  switch: { padding: theme.base.space[0.5], borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  options: { flexDirection: 'row' },
  thumb: { position: 'absolute', top: 0, bottom: 0, borderRadius: theme.base.radius.sm, borderCurve: 'continuous', overflow: 'hidden' },
  option: { minWidth: 0, minHeight: 34, alignItems: 'center', justifyContent: 'center' },
  // O recuo fica no texto: na opção ele somaria na largura, e o fundo que desliza não cairia em cima dela.
  optionText: { paddingHorizontal: theme.base.space[1], fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  legend: { marginTop: theme.base.space[2], minHeight: 19 },
  hint: { fontSize: theme.base.text.xs, lineHeight: 19 },
  extra: { paddingTop: theme.base.space[3] },
  notice: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingVertical: theme.base.space[2], paddingHorizontal: theme.base.space[3],
    borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  noticeTitle: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  small: { minHeight: 34, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[1.5], borderRadius: theme.base.radius.sm, borderCurve: 'continuous' },
  smallText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  line: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  unlock: { gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  code: { gap: theme.base.space[3], padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.sm, borderCurve: 'continuous' },
  codeWide: { flexDirection: 'row', alignItems: 'center' },
  codeText: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs, lineHeight: 19 },
  copy: { minHeight: 38, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.sm, borderCurve: 'continuous' },
  copyWide: { minWidth: 94, paddingHorizontal: theme.base.space[2] },
  outs: { borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  outsInLine: { flexDirection: 'row' },
  outRow: { minHeight: 64, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2] },
  outName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
}));
