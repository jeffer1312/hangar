import { useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { AccessibilityInfo, BackHandler, Keyboard, Pressable, ScrollView, Text, View, useWindowDimensions } from 'react-native';
import Animated, { Easing, FadeIn, FadeInDown, FadeOut, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withTiming } from 'react-native-reanimated';
import { LinearGradient } from 'expo-linear-gradient';
import { router } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { scheduleOnRN } from 'react-native-worklets';
import { useShallow } from 'zustand/react/shallow';
import {
  currentMainChoice, joinList, mainMachineDifferences, mainMachineDoneText, mainMachineGate, mainMachineLinkText, mainMachineProgress, MAIN_MACHINE_STEPS,
  type GateMachine, type MachineProgress, type MainMachineProgress, type MainMachineStep, type MainMachineStepState,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MACHINE_ICON_NAME } from '../tags/tagVisuals';
import { closeMainMachine, nextPace, retryMainMachine, saveChoice, settle, skipMainMachine, startPace, useMainMachine, useMainMachineFollow, type Pace } from './store';
import { OUT, Reveal, Stage, STAGE_HEIGHT, useAccentRamp, useClock, type StageMachine, type StagePhase } from './Stage';

const SHEET = Easing.bezierFn(0.32, 0.72, 0, 1);
// Enquanto espera a pessoa: outra tela dela pode ter escolhido.
const WAIT_READ_MS = 5_000;
const SEND_READ_MS = 700;
/** Sem a pergunta na tela, à espera de alguma poder ser escolhida. */
const RETURN_READ_MS = 15_000;
/** Depois disso a pessoa segue, e o resto continua sozinho nas máquinas. */
const SLOW_MS = 20_000;
/** A principal vai ao centro e as linhas se desenham antes do primeiro ícone partir. */
const LAUNCH_MS = 1_400;
const MAX_WIDTH = 560;
const ROW = 62;
const STEPS: Record<MainMachineStep, { icon: IconName; title: () => string; hint: () => string }> = {
  settings: { icon: 'SlidersHorizontal', title: m.main_machine_step_settings, hint: m.main_machine_step_settings_hint },
  keys: { icon: 'Key', title: m.main_machine_step_keys, hint: m.main_machine_step_keys_hint },
  rules: { icon: 'FileText', title: m.main_machine_step_rules, hint: m.main_machine_step_rules_hint },
};

/** O ícone da etiqueta da máquina, quando a pessoa escolheu um. */
export function useMachineIcons(ids: readonly string[]): Record<string, IconName> {
  const icons = useSessions(useShallow((s) => ids.map((id) => s.tags?.[id]?.machine?.icon ?? null)));
  return useMemo(() => Object.fromEntries(ids.map((id, index): [string, IconName] => {
    const icon = icons[index];
    return [id, icon ? MACHINE_ICON_NAME[icon] : 'Monitor'];
  })), [ids, icons]);
}

/** A pergunta obrigatória, por cima de tudo: nem o voltar nem o gesto a fecham, só a escolha ou a falta de quem escolher. */
export function MainMachineGate() {
  const asking = useMainMachine((s) => s.asking);
  const pending = useMainMachine((s) => s.pending);
  return asking ? <Question /> : pending ? <Waiting /> : null;
}

/** Ninguém podia ser escolhido: o app segue livre, e a pergunta volta com a primeira que puder. */
function Waiting() {
  const away = useContext(WorkingMarkPaused);
  const servers = useServers((s) => s.servers);
  const reads = useMainMachine((s) => s.reads);
  const choosable = useMemo(() => mainMachineGate(servers, reads, null).machines.some((machine) => machine.choosable), [servers, reads]);
  useMainMachineFollow(!away && !choosable, RETURN_READ_MS);
  useEffect(() => { if (choosable) void retryMainMachine(); }, [choosable]);
  return null;
}

/** O passo a passo da tela sobre o andamento de verdade. */
function usePace(progress: MainMachineProgress, start: number | null): { pace: Pace; settled: boolean } {
  // Outra partida começa do zero já no primeiro quadro, sem herdar as linhas da anterior.
  const fresh = useMemo(() => startPace(start ?? 0), [start]);
  const [held, setHeld] = useState<{ start: number | null; pace: Pace } | null>(null);
  const pace = held && held.start === start ? held.pace : fresh;
  const [turn, setTurn] = useState(0);
  useEffect(() => {
    if (start === null) return;
    const next = nextPace(pace, progress, Date.now());
    if (next.pace !== pace) { setHeld({ start, pace: next.pace }); return; }
    if (next.wait === null) return;
    const timer = setTimeout(() => setTurn((n) => n + 1), next.wait);
    return () => clearTimeout(timer);
  }, [pace, progress, start, turn]);
  // Ninguém mais envia nem espera, e o que a tela começou a mostrar terminou.
  const settled = start !== null && progress.finished && pace.since === null && nextPace(pace, progress, Number.MAX_SAFE_INTEGER).pace === pace;
  return { pace, settled };
}

function Question() {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const { width, height, fontScale } = useWindowDimensions();
  const still = useReducedMotion();
  const away = useContext(WorkingMarkPaused);
  const clock = useClock(!still && !away);
  const servers = useServers((s) => s.servers);
  const reads = useMainMachine((s) => s.reads);
  const failed = useMainMachine((s) => s.failed);
  const remembered = useMainMachine((s) => s.remembered);

  const [main, setMain] = useState<string | null>(null);
  const [apart, setApart] = useState<readonly string[]>([]);
  const [phase, setPhase] = useState<StagePhase>('choose');
  const [start, setStart] = useState<number | null>(null);
  const [slow, setSlow] = useState(false);
  const [error, setError] = useState('');
  const [refusals, setRefusals] = useState(0);
  useMainMachineFollow(!away && phase !== 'done', phase === 'linking' ? SEND_READ_MS : WAIT_READ_MS, phase === 'linking');

  const gate = useMemo(() => mainMachineGate(servers, reads, remembered), [servers, reads, remembered]);
  const choice = useMemo(() => currentMainChoice(servers, reads, remembered), [servers, reads, remembered]);
  const progress = useMemo(() => mainMachineProgress(servers, reads, remembered, failed), [servers, reads, remembered, failed]);
  const { pace, settled } = usePace(progress, start);
  const ids = useMemo(() => gate.machines.map((machine) => machine.server), [gate]);
  const icons = useMachineIcons(ids);
  const trouble = progress.machines.filter((machine) => machine.state === 'failed' || machine.state === 'unlinked');

  // ---- Entrada e saída ----
  const lift = useSharedValue(still ? 0 : 1);
  const leaving = useRef(false);
  useEffect(() => {
    Keyboard.dismiss();
    lift.value = still ? 0 : withTiming(0, { duration: 550, easing: SHEET });
  }, [lift, still]);
  const leave = (then?: () => void) => {
    if (leaving.current) return;
    leaving.current = true;
    const finish = () => { closeMainMachine(); void settle(); then?.(); };
    if (still) { finish(); return; }
    lift.value = withTiming(1, { duration: 450, easing: SHEET }, () => { scheduleOnRN(finish); });
  };
  // Com diferença, a tela de decidir continua desta, no mesmo fundo.
  const next = () => {
    haptic.selection();
    if (leaving.current) return;
    if (phase !== 'done' || !mainMachineDifferences(servers, reads).length) { leave(); return; }
    leaving.current = true;
    closeMainMachine(true);
    void settle();
  };
  const slide = useAnimatedStyle(() => ({ transform: [{ translateY: lift.value * height }] }));
  useEffect(() => {
    const back = BackHandler.addEventListener('hardwareBackPress', () => true);
    return () => back.remove();
  }, []);

  // Escolhida em outro aparelho, ou sem ninguém para escolher: sai da frente. Sem escolha, a pergunta volta quando alguma puder ser a principal.
  const pointless = !!choice || gate.machines.length < 2 || !gate.machines.some((machine) => machine.choosable);
  useEffect(() => { if (phase === 'choose' && pointless) leave(); }, [phase, pointless]);

  useEffect(() => {
    if (phase !== 'linking') return;
    const timer = setTimeout(() => setSlow(true), SLOW_MS);
    return () => clearTimeout(timer);
  }, [phase]);
  const [saved, setSaved] = useState(false);
  // A entrada em fila é da abertura; de volta de uma falha, a lista aparece logo.
  const opened = useRef(false);
  useEffect(() => {
    if (phase !== 'linking' || !saved || !settled) return;
    setPhase('done');
    if (trouble.length) haptic.attention(); else haptic.connected();
  }, [phase, saved, settled, trouble.length]);

  // ---- Toques ----
  const receivers = gate.machines.filter((machine) => machine.server !== main && !apart.includes(machine.server));
  const tapRow = (machine: GateMachine) => {
    haptic.selection();
    setError('');
    if (!main) setMain(machine.server);
    else if (machine.server === main) { setMain(null); setApart([]); }
    else setApart((list) => list.includes(machine.server) ? list.filter((id) => id !== machine.server) : [...list, machine.server]);
  };
  const link = async () => {
    if (!main) return;
    haptic.selection();
    const again = phase === 'done';
    opened.current = true;
    setError(''); setSlow(false); setSaved(false);
    setPhase('linking'); setStart(Date.now() + (still ? 0 : LAUNCH_MS));
    const result = await saveChoice(main, apart);
    if (leaving.current) return;
    if (result.saved) { setSaved(true); return; }
    haptic.error();
    setSlow(false);
    setRefusals((n) => n + 1);
    // Na segunda tentativa a escolha já vale: volta ao resultado dela, com as linhas dele, e não à pergunta.
    if (again) setPhase('done'); else { setPhase('choose'); setStart(null); }
    const names = result.failed.map((one) => one.name);
    setError([m.main_machine_save_failed({ machines: joinList(names.length ? names : [gate.machines.find((one) => one.server === main)?.name ?? '']) }),
      ...result.failed.map((one) => one.reason)].join('\n'));
  };

  // ---- Palco ----
  const beats = MAIN_MACHINE_STEPS.filter((step) => pace.steps[step] !== 'waiting').length;
  const machines = useMemo(() => gate.machines.map((machine): StageMachine => {
    const now = progress.machines.find((one) => one.server === machine.server);
    const role = machine.server === main ? 'main' : apart.includes(machine.server) ? 'apart' : 'receives';
    const off = role !== 'main' && machine.status === 'offline';
    return {
      id: machine.server, name: machine.name, icon: icons[machine.server] ?? 'Monitor', role, off,
      sent: phase === 'choose' || role !== 'receives' ? [] : MAIN_MACHINE_STEPS.map((step) => pace.steps[step] !== 'waiting' && (off || (!!now && now.steps[step] !== 'waiting'))),
      badge: phase !== 'done' || role === 'apart' ? null : now?.state === 'later' ? 'later' : now?.state === 'failed' || now?.state === 'unlinked' ? 'warn'
        : now?.state === 'done' ? 'ok' : 'later',
    };
  }), [gate, progress, main, apart, icons, phase, pace.steps]);

  const column = Math.min(width, MAX_WIDTH);
  const top = Math.max(insets.top - 8, theme.base.space[3]);
  const bottom = Math.max(insets.bottom, theme.base.space[4]);
  // Letra grande e tela baixa: o palco cede lugar à lista; o botão nunca sai da tela.
  const text = Math.max(1, fontScale);
  const room = (rows: number) => (height - top - 104 * text - 80 - 18 * text - bottom - Math.min(gate.machines.length, rows) * ROW * text) / STAGE_HEIGHT;
  const scale = Math.min(1, Math.max(0.5, room(4)));
  // Sem lugar nem para ele pela metade com duas máquinas à vista: some, e só o botão fica fora da rolagem.
  const roomy = room(2) >= 0.5;
  const scroll = useRef<ScrollView>(null);
  useEffect(() => { scroll.current?.scrollTo({ y: 0, animated: false }); }, [phase]);
  // Só depois de a principal ter gravado: antes disso, continuar fecharia a pergunta sem escolha.
  const late = phase === 'linking' && slow && !!choice;

  const [title, body] = phase === 'done'
    ? trouble.length ? [m.main_machine_partial_title(), m.main_machine_partial_body()] : [m.main_machine_done_title(), mainMachineDoneText(progress)]
    : phase === 'linking' ? [m.main_machine_linking_title(), late ? m.main_machine_slow_body() : m.main_machine_linking_body()]
      : main ? [m.main_machine_receive_title(), m.main_machine_receive_body()] : [m.main_machine_choose_title(), m.main_machine_choose_body()];
  useEffect(() => { AccessibilityInfo.announceForAccessibility(`${title}. ${body}`); }, [title, body]);
  const told = useRef(pace.steps);
  useEffect(() => {
    const before = told.current;
    told.current = pace.steps;
    for (const step of MAIN_MACHINE_STEPS) {
      const state = pace.steps[step];
      if (state !== before[step] && (state === 'done' || state === 'failed')) AccessibilityInfo.announceForAccessibility(`${STEPS[step].title()}. ${stepText(step, state)}`);
    }
  }, [pace.steps]);
  // Por último: o aviso novo cala o anterior, e o erro é o que não pode faltar.
  useEffect(() => { if (error) AccessibilityInfo.announceForAccessibility(error); }, [error]);

  const problem = error ? <Text accessibilityRole="alert" onLayout={roomy ? undefined : () => scroll.current?.scrollToEnd()} style={[styles.error, { color: theme.tokens.status.error }]}>{error}</Text> : null;
  const hint = <Text style={[styles.hint, { color: c.faint }]}>{m.main_machine_later_hint()}</Text>;

  return <Animated.View accessibilityViewIsModal style={[StyleSheet.absoluteFill, { backgroundColor: theme.tokens.bg.base }, slide]}>
    <Glow clock={clock} color={theme.tokens.accent.base} />
    <View style={[styles.column, { width: column, paddingTop: top }]}>
      <ScrollView ref={scroll} style={styles.flex} contentContainerStyle={styles.scroll} alwaysBounceVertical={false}>
      {roomy ? <View style={{ height: STAGE_HEIGHT * scale }}>
        <View style={[styles.stage, { left: (column - column / scale) / 2, transform: [{ scale }] }]}>
          <Stage machines={machines} picked={!!main} phase={phase} beats={beats} width={column / scale} clock={clock} />
        </View>
      </View> : null}
      <View style={styles.text}>
        <Animated.View key={title} entering={still ? undefined : FadeInDown.duration(350).easing(OUT).withInitialValues({ transform: [{ translateY: 8 }] })}
          exiting={still ? undefined : FadeOut.duration(200)}>
          <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{title}</Text>
          <Text style={[styles.body, { color: c.muted }]}>{body}</Text>
        </Animated.View>
      </View>
      <View style={styles.list}>
        {phase === 'choose' ? <Fade still={still}>
          {gate.machines.map((machine, index) => <ChoiceRow key={machine.server} machine={machine} icon={icons[machine.server] ?? 'Monitor'} lead={opened.current ? 0 : 1250 + index * 60}
            mode={!main ? 'pick' : machine.server === main ? 'main' : 'check'} checked={!apart.includes(machine.server)} onPress={() => tapRow(machine)} />)}
        </Fade> : <Fade still={still}>
          {receivers.length ? MAIN_MACHINE_STEPS.map((step, index) => <StepRow key={step} step={step} index={index} state={pace.steps[step]} />) : null}
          {phase === 'done' ? trouble.map((machine) => <Trouble key={machine.server} machine={machine}
            onLink={() => leave(() => router.push({ pathname: '/config/maquina', params: { id: machine.server, view: 'peers' } } as never))} />) : null}
        </Fade>}
        {roomy ? null : <>{problem}{hint}</>}
      </View>
      </ScrollView>
      <View style={[styles.foot, { paddingBottom: bottom }]}>
        {roomy ? problem : null}
        <View style={styles.actions}>
          {phase === 'done' && trouble.length ? <GhostButton label={m.main_machine_retry()} onPress={() => { void link(); }} /> : null}
          {phase === 'choose' && refusals > 1 ? <GhostButton label={m.main_machine_continue()} onPress={() => { haptic.selection(); skipMainMachine(); leave(); }} /> : null}
          {phase === 'done' || late ? <MainButton label={m.main_machine_continue()} look="plain" onPress={next} />
            : phase === 'linking' ? <MainButton label={m.main_machine_syncing()} look="busy" />
              : main ? <MainButton label={error ? m.main_machine_retry() : mainMachineLinkText(gate.machines.find((one) => one.server === main)?.name ?? '', receivers.length)}
                look="accent" onPress={() => { void link(); }} />
                : <MainButton label={m.main_machine_pick()} look="off" />}
        </View>
        {roomy ? hint : null}
      </View>
    </View>
  </Animated.View>;
}

/** Enche a coluna e troca de conteúdo desbotando. */
function Fade({ still, children }: { still: boolean; children: ReactNode }) {
  return <Animated.View entering={still ? undefined : FadeIn.duration(220).delay(150)} exiting={still ? undefined : FadeOut.duration(200)}>{children}</Animated.View>;
}

/** `steady`: já nasce aceso, para trocar de tela sem piscar. */
export function Glow({ clock, color, steady = false }: { clock: ReturnType<typeof useClock>; color: string; steady?: boolean }) {
  const still = useReducedMotion() || steady;
  const light = useSharedValue(still ? 1 : 0);
  useEffect(() => { light.value = still ? 1 : withDelay(350, withTiming(1, { duration: 900, easing: OUT })); }, [light, still]);
  const anim = useAnimatedStyle(() => ({ opacity: light.value * (0.8 + 0.2 * Math.sin(clock.value * 1.7)) }));
  return <Animated.View pointerEvents="none" style={[styles.glow, anim]}>
    <LinearGradient colors={[withAlpha(color, 0.1), withAlpha(color, 0.24), withAlpha(color, 0)]} locations={[0, 0.38, 1]} style={styles.flex} />
  </Animated.View>;
}

/** Uma máquina: rádio enquanto se escolhe a principal, caixa depois; tocar na principal volta à escolha dela. */
function ChoiceRow({ machine, icon, lead, mode, checked, onPress }: {
  machine: GateMachine; icon: IconName; lead: number; mode: 'pick' | 'main' | 'check'; checked: boolean; onPress: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const main = mode === 'main';
  const text = main ? m.main_machine_change_tap() : mode === 'check' && !checked ? m.main_machine_apart() : machine.text;
  const disabled = mode === 'pick' ? !machine.choosable : mode === 'check' && !machine.separable;
  const accent = theme.tokens.accent.base;
  return <Animated.View entering={still ? undefined : FadeInDown.duration(450).delay(lead).easing(OUT).withInitialValues({ transform: [{ translateY: 12 }] })}>
    <Pressable accessibilityRole={mode === 'check' ? 'checkbox' : 'radio'} accessibilityLabel={machine.name} accessibilityValue={{ text: main ? `${m.main_machine_badge()}. ${text}` : text }}
      accessibilityState={{ checked: main || (mode === 'check' && checked), disabled }} disabled={disabled} onPress={onPress}
      style={({ pressed }) => [styles.row, { borderColor: c.border, backgroundColor: pressed ? c.hover : theme.tokens.fillSubtle,
        opacity: mode === 'pick' && disabled ? 0.5 : mode === 'check' && !checked ? 0.6 : 1 }]}>
      <Reveal on={main} from={1} duration={180} style={[StyleSheet.absoluteFill, styles.rowOn, { borderColor: accent, backgroundColor: withAlpha(accent, 0.15) }]} />
      <Icon name={icon} size={21} color={c.muted} />
      <View style={styles.rowText}>
        <Text style={[styles.rowName, { color: c.text }]}>{machine.name}</Text>
        <Text style={[styles.rowHint, { color: c.muted }]}>{text}</Text>
      </View>
      {main ? <Text style={[styles.pill, { color: c.accentText, backgroundColor: c.accentDim }]}>{m.main_machine_badge()}</Text>
        : <View style={[mode === 'pick' ? styles.radio : styles.check, { borderColor: c.faint }]}>
          <Reveal on={mode === 'check' && checked} from={0.7} style={[styles.checkOn, { backgroundColor: accent }]}><Icon name="Check" size={14} color={theme.ink.onAction} /></Reveal>
        </View>}
    </Pressable>
  </Animated.View>;
}

const stepText = (step: MainMachineStep, state: MainMachineStepState): string => (state === 'sending' ? m.main_machine_sending() : state === 'done' ? m.main_machine_sent()
  : state === 'failed' ? m.main_machine_step_failed() : STEPS[step].hint());

function StepRow({ step, index, state }: { step: MainMachineStep; index: number; state: MainMachineStepState }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const { icon, title } = STEPS[step];
  const { success, warning } = theme.tokens.status;
  const text = stepText(step, state);
  return <Animated.View accessible accessibilityLabel={`${title()}, ${text}`} style={styles.step}
    entering={still ? undefined : FadeInDown.duration(450).delay(250 + index * 70).easing(OUT).withInitialValues({ transform: [{ translateY: 14 }] })}>
    <View style={[styles.stepIcon, { backgroundColor: theme.tokens.bg.elevated, borderColor: theme.tokens.border.default }]}>
      <Icon name={icon} size={20} color={c.faint} />
      <Reveal on={state === 'sending'} from={0.94} style={[styles.stepFace, { backgroundColor: theme.tokens.text.primary, boxShadow: `0px 0px 0px 6px ${theme.tokens.fillSubtle}` }]}>
        <Icon name={icon} size={20} color={theme.tokens.text.inverse} />
      </Reveal>
      <Reveal on={state === 'done'} spring style={[styles.stepFace, styles.stepEdge, { backgroundColor: theme.tokens.bg.base, borderColor: withAlpha(success, 0.5) }]}>
        <View style={[StyleSheet.absoluteFill, { backgroundColor: withAlpha(success, 0.18) }]} />
        <Icon name="Check" size={21} color={success} />
      </Reveal>
      <Reveal on={state === 'failed'} spring style={[styles.stepFace, styles.stepEdge, { backgroundColor: theme.tokens.bg.base, borderColor: withAlpha(warning, 0.5) }]}>
        <View style={[StyleSheet.absoluteFill, { backgroundColor: withAlpha(warning, 0.18) }]} />
        <Icon name="TriangleAlert" size={20} color={warning} />
      </Reveal>
    </View>
    {index < MAIN_MACHINE_STEPS.length - 1 ? <View style={[styles.link, { backgroundColor: theme.tokens.border.strong }]}>
      <Reveal on={state === 'done'} from={1} duration={250} delay={50} style={[StyleSheet.absoluteFill, { backgroundColor: success }]} />
    </View> : null}
    <View style={styles.rowText}>
      <Text style={[styles.stepTitle, { color: c.text }]}>{title()}</Text>
      <Animated.Text key={state} entering={still ? undefined : FadeIn.duration(200)}
        style={[styles.stepText, { color: state === 'done' ? success : state === 'failed' ? warning : c.muted }]}>{text}</Animated.Text>
    </View>
  </Animated.View>;
}

/** Quem não recebeu, com o motivo e o que fazer. */
function Trouble({ machine, onLink }: { machine: MachineProgress; onLink: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const warning = theme.tokens.status.warning;
  const unlinked = machine.state === 'unlinked';
  return <View style={[styles.row, styles.trouble, { borderColor: withAlpha(warning, 0.4), backgroundColor: withAlpha(warning, 0.1) }]}>
    <Icon name="TriangleAlert" size={18} color={warning} />
    <View style={styles.rowText}>
      <Text style={[styles.rowName, { color: c.text }]}>{unlinked ? `${machine.name} · ${m.main_machine_unlinked()}` : machine.name}</Text>
      <Text style={[styles.rowHint, { color: c.muted }]}>{machine.reason}</Text>
      {unlinked ? <Pressable accessibilityRole="button" onPress={onLink} style={styles.inline}>
        <Text style={[styles.rowName, { color: c.accentText }]}>{m.main_machine_open_machines()}</Text>
      </Pressable> : null}
    </View>
  </View>;
}

export type ButtonLook = 'off' | 'accent' | 'busy' | 'plain' | 'done';

/** O botão cheio do mock: o fundo troca de tom por baixo do rótulo. */
export function MainButton({ label, look, onPress, compact = false }: { label: string; look: ButtonLook; onPress?: () => void; compact?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const ramp = useAccentRamp();
  const success = theme.tokens.status.success;
  const color = look === 'off' ? c.faint : look === 'accent' ? theme.ink.onAction : look === 'busy' ? c.accentText : look === 'done' ? success : theme.tokens.text.inverse;
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled: !onPress, busy: look === 'busy' }} disabled={!onPress} onPress={onPress}
    style={({ pressed }) => [styles.button, compact && styles.compact, { backgroundColor: theme.tokens.fillSubtle, transform: [{ scale: pressed ? 0.97 : 1 }] }]}>
    <Reveal on={look === 'accent'} from={1} style={StyleSheet.absoluteFill}><LinearGradient colors={ramp} style={styles.flex} /></Reveal>
    <Reveal on={look === 'busy'} from={1} style={[StyleSheet.absoluteFill, { backgroundColor: c.accentDim }]} />
    <Reveal on={look === 'plain'} from={1} style={[StyleSheet.absoluteFill, { backgroundColor: theme.tokens.text.primary }]} />
    <Reveal on={look === 'done'} from={1} style={[StyleSheet.absoluteFill, { backgroundColor: withAlpha(success, 0.18) }]} />
    <Text style={[styles.buttonText, { color }]}>{label}</Text>
  </Pressable>;
}

export function GhostButton({ label, onPress, disabled = false }: { label: string; onPress: () => void; disabled?: boolean }) {
  const c = useSettingsColors();
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled }} disabled={disabled} onPress={onPress}
    style={({ pressed }) => [styles.ghost, { borderColor: c.borderStrong, opacity: disabled ? 0.35 : 1 }, pressed && { backgroundColor: c.hover }]}>
    <Text style={[styles.ghostText, { color: c.text }]}>{label}</Text>
  </Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  column: { flex: 1, alignSelf: 'center' },
  glow: { position: 'absolute', top: 0, left: 0, right: 0, height: 430 },
  stage: { position: 'absolute', top: 0, transformOrigin: 'top' },
  text: { minHeight: 104, paddingHorizontal: theme.base.space[6] },
  title: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold, letterSpacing: -0.44, textAlign: 'center' },
  body: { marginTop: theme.base.space[2], fontSize: theme.base.text.sm, lineHeight: 21, textAlign: 'center' },
  scroll: { flexGrow: 1, paddingBottom: theme.base.space[2] },
  list: { paddingHorizontal: theme.base.space[4] },
  row: { minHeight: 54, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], marginBottom: theme.base.space[2], paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous', overflow: 'hidden' },
  rowOn: { borderWidth: 1.5, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  rowText: { flex: 1, minWidth: 0 },
  rowName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  rowHint: { fontSize: theme.base.text.xs, lineHeight: 18 },
  trouble: { alignItems: 'flex-start' },
  inline: { minHeight: 44, justifyContent: 'center', alignSelf: 'flex-start' },
  pill: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5],
    borderRadius: theme.base.radius.full, overflow: 'hidden' },
  radio: { width: 22, height: 22, borderWidth: 2, borderRadius: theme.base.radius.full },
  check: { width: 22, height: 22, borderWidth: 2, borderRadius: theme.base.radius.sm },
  checkOn: { position: 'absolute', top: -2, left: -2, width: 22, height: 22, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  step: { minHeight: 68, flexDirection: 'row', gap: theme.base.space[4], paddingLeft: theme.base.space[2] },
  stepIcon: { width: 44, height: 44, borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  stepFace: { position: 'absolute', top: -1, left: -1, width: 44, height: 44, borderRadius: theme.base.radius.md, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  stepEdge: { borderWidth: 1, overflow: 'hidden' },
  link: { position: 'absolute', left: theme.base.space[2] + 21, top: 47, bottom: 3, width: 2 },
  stepTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  stepText: { fontSize: theme.base.text.xs, lineHeight: 19 },
  foot: { paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[2] },
  error: { marginBottom: theme.base.space[2], fontSize: theme.base.text.xs, lineHeight: 18, textAlign: 'center' },
  actions: { flexDirection: 'row', gap: theme.base.space[3] },
  hint: { marginTop: theme.base.space[3], fontSize: theme.base.text.xs, textAlign: 'center' },
  button: { flex: 1.4, minHeight: 50, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.md, borderCurve: 'continuous', overflow: 'hidden' },
  compact: { minHeight: 46 },
  buttonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, textAlign: 'center' },
  ghost: { flex: 1, minHeight: 46, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  ghostText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, textAlign: 'center' },
}));
