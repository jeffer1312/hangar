import { memo, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { AppState, Pressable, Text, View } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, {
  cancelAnimation, Easing, FadeIn, FadeInDown, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming,
} from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  computerClock, computerGoal, computerStepIcon, computerStepText, computerStopReason, formatDuration, getToolProgress, hasComputerSteps,
  isComputerRun, reachedAgent, splitComputerSteps, type ChatEvent, type ComputerStepIcon, type EtapaFerramenta,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { withAlpha } from '../../features/config/colors';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { Icon, type IconName } from '../../ui/Icon';
import { useOnScreen } from '../../ui/onScreen';
import { useNow } from '../../ui/useNow';
import { WorkingMarkPaused } from '../../ui/WorkingMark';

const READ_MS = 2000;
const STEPS_SHOWN = 4;
const DOT = 7;
const NODE = 22;
const ICONS: Record<ComputerStepIcon, IconName> = { window: 'AppWindow', click: 'MousePointerClick', key: 'Keyboard', text: 'TextCursorInput' };

export type ComputerRunPhase = 'running' | 'done' | 'stopped';

/** Tempo correndo, em componente próprio: o segundo que passa redesenha só ele. */
function Clock({ since }: { since: number }) {
  const now = useNow(!useContext(WorkingMarkPaused));
  return <Text style={styles.end}>{computerClock((now - since) / 1000)}</Text>;
}

function Spinner() {
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const turn = useSharedValue(0);
  useEffect(() => {
    if (still || paused) return;
    turn.value = withRepeat(withTiming(turn.value + 360, { duration: 900, easing: Easing.linear }), -1, false);
    return () => cancelAnimation(turn);
  }, [still, paused, turn]);
  const spin = useAnimatedStyle(() => ({ transform: [{ rotate: `${turn.value}deg` }] }));
  return <Animated.View style={[styles.spinner, { borderColor: theme.tokens.accent.dim, borderTopColor: theme.tokens.accent.base }, spin]} />;
}

function StepText({ verb, target, strong = false }: { verb: string; target: string; strong?: boolean }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.stepText, { color: strong ? theme.tokens.text.primary : theme.tokens.text.secondary }]} numberOfLines={1}>
    {verb}{target ? <Text style={[styles.target, { color: theme.tokens.text.primary }]}>{` ${target}`}</Text> : null}
  </Text>;
}

/** O texto do passo de agora: a troca esmaece; o primeiro só aparece. */
function NowText({ verb, target }: { verb: string; target: string }) {
  const reduced = useReducedMotion();
  const shown = useRef(false);
  useEffect(() => { shown.current = true; }, []);
  return <Animated.View key={`${verb} ${target}`} entering={reduced || !shown.current ? undefined : FadeIn.duration(160)}>
    <StepText verb={verb} target={target} strong />
  </Animated.View>;
}

/** A linha que liga os nós: metade em cada etapa, para acertar o meio também na etapa mais alta. */
function Links({ above, below }: { above: boolean; below: boolean }) {
  const { theme } = useUnistyles();
  const color = { backgroundColor: theme.tokens.border.default };
  return <>
    {above ? <View style={[styles.link, styles.linkAbove, color]} /> : null}
    {below ? <View style={[styles.link, styles.linkBelow, color]} /> : null}
  </>;
}

/** O cartão desenhado só com o que recebe: a conversa lê as etapas do servidor; a novidade traz as dela. */
export function ComputerRunView({ phase, goal, machine = '', steps, since = null, seconds = null, reason = '', open, all = false,
  freshFrom = Infinity, onToggle, onShowAll, onAnswer }: {
  phase: ComputerRunPhase;
  goal: string;
  machine?: string;
  steps: readonly EtapaFerramenta[];
  /** Quando começou, no relógio deste aparelho (ms): só serve para o tempo que corre. */
  since?: number | null;
  /** Quanto levou, depois que acabou. */
  seconds?: number | null;
  reason?: string;
  open: boolean;
  all?: boolean;
  /** A partir de qual etapa a entrada é animada. */
  freshFrom?: number;
  onToggle?: () => void;
  onShowAll?: () => void;
  onAnswer?: () => void;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const entering = useMemo(() => (reduced ? undefined
    : FadeInDown.duration(200).easing(Easing.bezier(0.2, 0.8, 0.2, 1)).withInitialValues({ opacity: 0, transform: [{ translateY: 6 }] })), [reduced]);
  const { tokens } = theme;
  const running = phase === 'running';
  const { done, now } = splitComputerSteps(steps, running);
  const from = all ? 0 : Math.max(0, done.length - STEPS_SHOWN);
  const start = steps[0]?.t ?? null;
  const title = running ? m.computer_run_live() : phase === 'done' ? m.computer_run_done() : m.computer_run_stopped();
  const actions = !done.length ? '' : done.length === 1 ? m.computer_run_actions_1() : m.computer_run_actions({ n: done.length });
  const total = running ? '' : [actions, seconds === null ? '' : formatDuration(seconds)].filter(Boolean).join(' · ');
  const doing = now ? computerStepText(now, true) : { verb: m.computer_phase_connecting(), target: '' };
  const stopped = phase === 'stopped' && reason ? m.computer_run_stop_reason({ reason }) : '';
  return (
    <View style={styles.card}>
      <Pressable onPress={onToggle} style={({ pressed }) => [styles.head, pressed && { backgroundColor: tokens.bg.hover }]}
        accessibilityRole="button" accessibilityLabel={[title, machine, total].filter(Boolean).join(', ')} accessibilityState={{ expanded: open }}>
        <View style={[styles.dot, { backgroundColor: running ? tokens.accent.base : phase === 'done' ? tokens.status.success : tokens.status.error }]} />
        <Text style={[styles.title, { color: tokens.text.primary }]} numberOfLines={1}>{title}</Text>
        {machine ? <Text style={styles.machine} numberOfLines={1}>{machine}</Text> : null}
        <View style={styles.space} />
        {running ? (since === null ? null : <Clock since={since} />) : total ? <Text style={styles.end}>{total}</Text> : null}
        <DisclosureChevron open={open} color={tokens.text.muted} />
      </Pressable>
      {open ? (
        <View style={styles.body}>
          {goal ? <Text style={styles.goal} numberOfLines={2}>{goal}</Text> : null}
          {from ? (
            <Pressable onPress={onShowAll} style={[styles.step, styles.more]} accessibilityRole="button">
              <Links above={false} below />
              <View style={styles.node}><Icon name="EllipsisVertical" size={15} color={tokens.text.muted} /></View>
              <Text style={styles.moreText}>{from === 1 ? m.computer_run_earlier_1() : m.computer_run_earlier({ n: from })}</Text>
            </Pressable>
          ) : null}
          {done.slice(from).map((step, k) => {
            const i = from + k;
            const { verb, target } = computerStepText(step);
            const at = step.t != null && start != null ? computerClock(step.t - start) : '';
            return (
              <Animated.View key={i} entering={i >= freshFrom ? entering : undefined} style={styles.step}
                accessible accessibilityLabel={[[verb, target].filter(Boolean).join(' '), at].filter(Boolean).join(', ')}>
                <Links above={i > 0} below={i < done.length - 1 || running || !!stopped} />
                <View style={[styles.node, { backgroundColor: tokens.fillSubtle }]}>
                  <Icon name={ICONS[computerStepIcon(step.action)]} size={13} color={tokens.text.muted} />
                </View>
                <View style={styles.text}><StepText verb={verb} target={target} /></View>
                <Text style={styles.time}>{at}</Text>
              </Animated.View>
            );
          })}
          {running ? (
            <View style={[styles.step, styles.now]}>
              <View style={[styles.nowFill, { backgroundColor: tokens.accent.dim }]} />
              <View style={styles.node}><Spinner /></View>
              <View style={styles.text} accessibilityLiveRegion="polite"><NowText {...doing} /></View>
            </View>
          ) : null}
          {stopped ? (
            <View style={styles.step}>
              <Links above={done.length > 0} below={false} />
              <View style={[styles.node, { backgroundColor: withAlpha(tokens.status.error, 0.16) }]}><Icon name="X" size={13} color={tokens.status.error} /></View>
              <Text style={[styles.stepText, styles.reason, { color: tokens.text.primary }]} numberOfLines={3}>{stopped}</Text>
              {seconds === null ? null : <Text style={styles.time}>{computerClock(seconds)}</Text>}
            </View>
          ) : null}
          {!running && onAnswer ? (
            <Pressable onPress={onAnswer} style={styles.answer} accessibilityRole="button">
              <Text style={[styles.answerText, { color: tokens.text.secondary }]}>{m.computer_run_see_answer()}</Text>
            </Pressable>
          ) : null}
        </View>
      ) : null}
    </View>
  );
}

interface Run {
  steps: EtapaFerramenta[];
  startedAt: number | null;
  /** Respostas vazias seguidas: a chamada pode não ter gravado a primeira etapa ainda. */
  empties: number;
  loaded: boolean;
  /** Lida depois de acabar: não muda mais. */
  ended: boolean;
  failed: boolean;
  /** Escolha da pessoa; sem ela, aberto enquanto roda ou se parou. */
  open?: boolean;
  all?: boolean;
}
const EMPTY: Run = { steps: [], startedAt: null, empties: 0, loaded: false, ended: false, failed: false };
// A lista desmonta a linha fora da tela: o que já foi lido e a escolha de abrir ficam aqui, pelo id da chamada.
// ponytail: teto fixo de entradas, a mais antiga sai primeiro.
const RUNS_KEPT = 200;
const kept = new Map<string, Run>();
function keep(id: string, change: Partial<Run>): Run {
  const next = { ...(kept.get(id) ?? EMPTY), ...change };
  kept.delete(id);
  kept.set(id, next);
  if (kept.size > RUNS_KEPT) kept.delete(kept.keys().next().value as string);
  return next;
}

/** As chamadas do turno atual ainda sem resultado. A de antes da última mensagem é de um turno interrompido. */
export function openComputerRuns(events: readonly ChatEvent[]): string[] {
  const answered = new Set<string>();
  const open: string[] = [];
  for (let i = events.length - 1; i >= 0; i--) {
    const ev = events[i];
    if (reachedAgent(ev)) break;
    if (!ev.tool_use_id) continue;
    if (ev.kind === 'tool_result') answered.add(ev.tool_use_id);
    else if (ev.kind === 'tool_use' && isComputerRun(ev) && !answered.has(ev.tool_use_id)) open.push(ev.tool_use_id);
  }
  return open;
}

function useAppActive(): boolean {
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  return active;
}

/** Uma chamada do Computer Use na conversa, com as etapas lidas do servidor. Sem etapas separadas, fica o `fallback`. */
export const ComputerRun = memo(function ComputerRun({ use, result, live, sessionName, serverId, onOpen, onExpand, fallback }: {
  use: ChatEvent;
  result: ChatEvent | null;
  /** O turno desta chamada ainda está aberto. */
  live: boolean;
  sessionName: string;
  serverId: string;
  onOpen: (use: ChatEvent) => void;
  onExpand?: () => void;
  fallback: ReactNode;
}) {
  const id = use.tool_use_id ?? '';
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  // O objeto do servidor muda a cada atualização da store e recomeçaria a leitura.
  const latestServer = useRef(server);
  latestServer.current = server;
  const { ref, onLayout, visible } = useOnScreen();
  const parentPaused = useContext(WorkingMarkPaused);
  const focused = useIsFocused();
  const active = useAppActive();
  const watched = visible && focused && active && !parentPaused && !!server;
  const running = live && !result;
  const [run, setRun] = useState(() => kept.get(id) ?? EMPTY);
  const [freshFrom, setFreshFrom] = useState(Infinity);

  useEffect(() => {
    if (!watched || (!running && kept.get(id)?.ended)) return;
    let alive = true;
    // A primeira leitura traz o que já tinha acontecido: isso não é animado.
    let first = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const read = async () => {
      try {
        const steps = await getToolProgress(sessionName, id, latestServer.current);
        if (!alive) return;
        const before = kept.get(id) ?? EMPTY;
        const had = splitComputerSteps(before.steps, running).done.length;
        if (!first && splitComputerSteps(steps, running).done.length > had) setFreshFrom(had);
        first = false;
        const age = steps[0]?.age_s;
        setRun(keep(id, {
          steps: steps.length ? steps : before.steps,
          startedAt: before.startedAt ?? (age == null ? null : Date.now() - age * 1000),
          empties: steps.length ? 0 : before.empties + 1,
          loaded: true, ended: !running, failed: false,
        }));
        if (!running) return;
      } catch (e) {
        if (!alive) return;
        if (!kept.get(id)?.failed) console.warn('ComputerRun: etapas não lidas', e);
        setRun(keep(id, { failed: true }));
      }
      timer = setTimeout(read, READ_MS);
    };
    void read();
    return () => { alive = false; clearTimeout(timer); };
  }, [watched, running, id, sessionName]);

  const steps = run.steps;
  const has = hasComputerSteps(steps);
  const plain = !has && (steps.length > 0 || run.empties > 1 || (!running && (run.ended || run.failed)));
  const reason = result ? computerStopReason(result.result ?? '', !!result.is_error) : null;
  const phase: ComputerRunPhase = running ? 'running' : result && reason === null ? 'done' : 'stopped';
  const open = run.open ?? phase !== 'done';
  const start = steps[0]?.t ?? null;
  const end = result?.ts ?? steps[steps.length - 1]?.t ?? null;
  const { goal, machine } = computerGoal(use.tool_input);
  const toggle = () => {
    if (!open) onExpand?.();
    setFreshFrom(Infinity);
    setRun(keep(id, { open: !open }));
  };
  return (
    <View ref={ref} onLayout={onLayout} collapsable={false}>
      {plain ? fallback
        // Acabou antes de ser lida: qual dos dois desenhos vale só a resposta diz, e o errado piscaria.
        : !has && !running && !run.loaded ? <View style={styles.unread} />
          : <WorkingMarkPaused.Provider value={!watched}>
            <ComputerRunView phase={phase} goal={goal} machine={machine} steps={steps} since={run.startedAt}
              seconds={start !== null && end !== null ? Math.max(0, end - start) : null} reason={reason ?? ''} open={open} all={run.all} freshFrom={freshFrom}
              onToggle={toggle} onShowAll={() => { onExpand?.(); setRun(keep(id, { all: true })); }} onAnswer={() => onOpen(use)} />
          </WorkingMarkPaused.Provider>}
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  card: { maxWidth: 600 },
  unread: { height: 44 },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44, borderRadius: theme.base.radius.sm },
  dot: { width: DOT, height: DOT, borderRadius: theme.base.radius.full },
  // O encolhimento pesa pelo tamanho do texto: a máquina cede antes do título.
  title: { flexShrink: 1, ...theme.type.control },
  machine: { flexShrink: 100, minWidth: 0, ...theme.type.meta, color: theme.tokens.text.muted },
  space: { flexGrow: 1 },
  end: { flexShrink: 0, ...theme.type.meta, color: theme.tokens.text.muted, fontVariant: ['tabular-nums'] },
  // Tudo de dentro começa na coluna do título, depois do ponto.
  body: { paddingLeft: DOT + theme.base.space[2] },
  goal: { ...theme.type.meta, color: theme.tokens.text.muted, marginTop: -theme.base.space[2], marginBottom: theme.base.space[2] },
  step: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 32 },
  node: { width: NODE, height: NODE, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  link: { position: 'absolute', left: NODE / 2 - 0.5, width: 1 },
  linkAbove: { top: 0, bottom: '50%', marginBottom: theme.base.space[3] },
  linkBelow: { top: '50%', bottom: 0, marginTop: theme.base.space[3] },
  text: { flex: 1, minWidth: 0 },
  stepText: { ...theme.type.label, fontWeight: theme.base.weight.normal },
  target: { fontWeight: theme.base.weight.medium },
  time: { ...theme.type.caption, color: theme.tokens.text.muted, fontVariant: ['tabular-nums'] },
  more: { minHeight: 44 },
  moreText: { ...theme.type.meta, color: theme.tokens.text.muted },
  now: { minHeight: 40, marginTop: theme.base.space[0.5] },
  nowFill: { position: 'absolute', top: 0, bottom: 0, left: -6, right: -10, borderRadius: theme.base.radius.md },
  spinner: { width: 16, height: 16, borderRadius: theme.base.radius.full, borderWidth: 2 },
  reason: { flex: 1, minWidth: 0, paddingVertical: theme.base.space[1.5] },
  answer: { minHeight: 44, justifyContent: 'center', alignSelf: 'flex-start' },
  answerText: { ...theme.type.meta, fontWeight: theme.base.weight.medium },
}));
