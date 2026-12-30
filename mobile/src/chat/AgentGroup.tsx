import { createContext, memo, useContext, useMemo, useState, type ComponentProps, type ReactNode } from 'react';
import { Animated as NativeAnimated, Easing, Pressable, Text, View } from 'react-native';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { LinearGradient } from 'expo-linear-gradient';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { formatElapsed, matchAgentSubagent, subagentsCountLabel, type AgentRun, type ChatEvent, type SubagentRun } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../theme/superficie';
import { DisclosureChevron } from '../ui/DisclosureChevron';
import { Icon, type IconName } from '../ui/Icon';
import { ORB } from '../ui/orbFrame';
import { PauseOffScreen } from '../ui/onScreen';
import { loopCurve, useNativeLoop } from '../ui/useNativeLoop';
import { WorkingMarkPaused } from '../ui/WorkingMark';
import { useNow } from '../ui/useNow';
import { agentLine, groupFacts, lineSummary, openLine, type AgentLine } from './agentLines';
import { doneLabel, failedLabel, SubagentsButton } from './SubagentsButton';
import { callsLabel } from './tools/fold';
import { WorkingLabel } from './WorkingLabel';

// Subagentes lançados juntos: um grupo só, em acordeão. A mesma linha serve ao fim da conversa, enquanto alguém roda, e
// à conversa, depois que o último termina.

export interface AgentRuns {
  runs: readonly AgentRun[];
  subs: readonly SubagentRun[];
  error: string;
  retry?: () => void;
  resultOf: (id: string) => ChatEvent | undefined;
  /** Abre a conversa de um subagente; sem `agentId`, a lista deles. */
  onOpen?: (agentId?: string, title?: string) => void;
}
/** Os dados vivos dos subagentes: mudam sem a linha da conversa mudar. */
export const AgentRunsContext = createContext<AgentRuns>({ runs: [], subs: [], error: '', resultOf: () => undefined });

type Call = { id: string; call?: ChatEvent };
const NOBODY: ReadonlySet<string> = new Set();

function useLines(calls: readonly Call[], running: ReadonlySet<string>): AgentLine[] {
  const { runs, subs, resultOf } = useContext(AgentRunsContext);
  return useMemo(() => calls.map(({ id, call }) => {
    const run = runs.find((item) => item.id === id);
    return agentLine({ id, call, run, sub: run && matchAgentSubagent(subs, run), running: running.has(id), resultOf });
  }), [calls, running, runs, subs, resultOf]);
}

/** Os que ainda rodam, no fim da conversa: a pílula é o único cabeçalho e a lista só abre no toque. Com a sessão parada,
 *  diz que seguem em segundo plano e corre uma linha na base, porque a sessão parece pronta. */
export const RunningAgents = memo(function RunningAgents({ held, running, count, since, working }: {
  held: readonly ChatEvent[]; running: readonly AgentRun[]; count: number; since: number | null; working: boolean;
}) {
  const { theme } = useUnistyles();
  const { onOpen, error } = useContext(AgentRunsContext);
  const [open, setOpen] = useState(false);
  const calls = useMemo<Call[]>(() => {
    const listed = new Set(held.map((call) => call.tool_use_id));
    return [...held.map((call) => ({ id: call.tool_use_id!, call })), ...running.filter((run) => !listed.has(run.id)).map(({ id }) => ({ id }))];
  }, [held, running]);
  const lines = useLines(calls, useMemo(() => new Set(running.map((run) => run.id)), [running]));
  const { done, failed } = groupFacts(lines);
  const list = lines.length > 0;
  return (
    <View style={styles.running}>
      {count > 0 ? <SubagentsButton count={count} since={since} variant="filled" background={!working} open={list ? open : undefined} done={done} failed={failed}
        onPress={list ? () => setOpen((v) => !v) : onOpen && (() => onOpen())} /> : null}
      {count > 0 && !working ? <PauseOffScreen><RunningLine color={theme.tokens.accent.base} track={theme.tokens.accent.dim} /></PauseOffScreen> : null}
      {list && open ? (
        <Appear style={[styles.box, { borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.8) }]}>
          <AgentLines lines={lines} />
          {/* Rodando no disco sem chamada nesta conversa: só a lista completa os mostra. */}
          {count > running.length && onOpen ? (
            <Pressable onPress={() => onOpen()} style={({ pressed }) => [styles.head, pressed && { backgroundColor: theme.tokens.bg.hover }]} accessibilityRole="button">
              <Text style={[styles.summary, { color: theme.tokens.accent.base }]}>{m.subagents_open_hint()}</Text>
            </Pressable>
          ) : null}
        </Appear>
      ) : null}
      {error ? <ReadError /> : null}
    </View>
  );
});

/** O grupo na conversa, depois que o último termina: uma linha fechada, que só abre no toque. */
export const AgentGroup = memo(function AgentGroup({ parts, onExpand }: { parts: ChatEvent[]; onExpand?: () => void }) {
  const { theme } = useUnistyles();
  const { error } = useContext(AgentRunsContext);
  const [open, setOpen] = useState(false);
  const calls = useMemo<Call[]>(() => parts.map((call) => ({ id: call.tool_use_id!, call })), [parts]);
  const lines = useLines(calls, NOBODY);
  const facts = groupFacts(lines);
  const title = subagentsCountLabel(lines.length);
  const detail = [facts.seconds !== null && formatElapsed(facts.seconds), facts.calls !== null && callsLabel(facts.calls)].filter(Boolean).join(' · ');
  const done = facts.done ? doneLabel(facts.done) : '';
  const failed = facts.failed ? failedLabel(facts.failed) : '';
  return (
    <View style={[styles.box, styles.group, { borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.8) }]}>
      <Pressable
        onPress={() => { if (!open) onExpand?.(); setOpen((v) => !v); }}
        style={({ pressed }) => [styles.head, pressed && { backgroundColor: theme.tokens.bg.hover }]}
        accessibilityRole="button"
        accessibilityLabel={[title, detail, done, failed].filter(Boolean).join(', ')}
        accessibilityState={{ expanded: open }}
      >
        <Icon name="Bot" size={14} color={theme.tokens.text.muted} />
        <Text style={[styles.title, { color: theme.tokens.text.primary }]} numberOfLines={1}>{title}</Text>
        <Text style={[styles.facts, { color: theme.tokens.text.muted }]} numberOfLines={1}>{detail}</Text>
        {done ? <Text style={[styles.outcome, { color: theme.tokens.status.success }]}>{done}</Text> : null}
        {failed ? <Text style={[styles.outcome, { color: theme.tokens.status.error }]}>{failed}</Text> : null}
        <DisclosureChevron open={open} color={theme.tokens.text.muted} />
      </Pressable>
      {open ? <Appear><AgentLines lines={lines} onExpand={onExpand} />{error ? <ReadError /> : null}</Appear> : null}
    </View>
  );
});

function Appear({ children, style }: { children: ReactNode; style?: ComponentProps<typeof Animated.View>['style'] }) {
  const reduced = useReducedMotion();
  return <Animated.View style={style} entering={reduced ? undefined : FadeIn.duration(180)}>{children}</Animated.View>;
}

const RUNNING_EASING = Easing.inOut(Easing.quad);

// Linha fina indeterminada: um brilho atravessa a base de tempos em tempos; parada com movimento reduzido.
// As pontas do brilho são a própria cor sem alfa: `transparent` puxa para o preto no meio do degradê do iOS.
function RunningLine({ color, track }: { color: string; track: string }) {
  const [width, setWidth] = useState(0);
  const reduced = useReducedMotion();
  const running = !useContext(WorkingMarkPaused) && !reduced && width > 0;
  const pass = useNativeLoop(running, 2400);
  const glow = width * 0.3;
  const slide = useMemo(() => ({ transform: [{ translateX: loopCurve(pass, (t) => -glow + RUNNING_EASING(t) * (width + glow)) }] }), [pass, glow, width]);
  return (
    <View testID="subagents-running-line" style={[styles.runningLine, { backgroundColor: track }]} pointerEvents="none"
      onLayout={(e) => setWidth(e.nativeEvent.layout.width)}>
      {running ? (
        <NativeAnimated.View style={[styles.runningGlow, { width: glow }, slide]}>
          <LinearGradient colors={[`${color}00`, color, `${color}00`]} start={{ x: 0, y: 0 }} end={{ x: 1, y: 0 }} style={styles.fill} />
        </NativeAnimated.View>
      ) : null}
    </View>
  );
}

function ReadError() {
  const { theme } = useUnistyles();
  const { error, retry } = useContext(AgentRunsContext);
  return (
    <View>
      <Text style={[styles.error, { color: theme.tokens.status.warning }]} accessibilityRole="alert">{error}</Text>
      {retry ? (
        <Pressable onPress={retry} style={styles.retry} accessibilityRole="button">
          <Text style={[styles.error, { color: theme.tokens.accent.base }]}>{m.sync_retry()}</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

/** Uma aberta por vez; sem escolha, abre a primeira que falhou. */
function AgentLines({ lines, onExpand }: { lines: AgentLine[]; onExpand?: () => void }) {
  const { theme } = useUnistyles();
  const [chosen, setChosen] = useState<string | null | undefined>(undefined);
  const opened = openLine(chosen, lines);
  return lines.map((line) => {
    const open = line.id === opened;
    return (
      <View key={line.id} style={[styles.line, open && { backgroundColor: theme.tokens.bg.hover }]}>
        <Pressable
          onPress={() => { if (!open) onExpand?.(); setChosen(open ? null : line.id); }}
          style={({ pressed }) => [styles.head, pressed && { backgroundColor: theme.tokens.bg.hover }]}
          accessibilityRole="button"
          accessibilityLabel={`${line.task}. ${lineSummary(line)}`}
          accessibilityState={{ expanded: open }}
        >
          <AgentLineHead line={line} open={open} />
          <DisclosureChevron open={open} color={theme.tokens.text.muted} />
        </Pressable>
        {open ? <Appear><AgentBody line={line} /></Appear> : null}
      </View>
    );
  });
}

const MARK: Record<Exclude<AgentLine['phase'], 'running'>, IconName> = { waiting: 'Hourglass', done: 'CircleCheck', failed: 'CircleX', unsure: 'CircleDashed' };

/** Estado, tarefa, ação de agora e tempo, sem toque nem estado próprio. A tarefa tem largura fixa para as ações começarem juntas. */
export function AgentLineHead({ line, open = false }: { line: AgentLine; open?: boolean }) {
  const { theme } = useUnistyles();
  const { success, error } = theme.tokens.status;
  const muted = theme.tokens.text.muted;
  const { phase } = line;
  return (
    <View style={styles.content}>
      <View style={open ? styles.leadOpen : styles.lead}>
        {phase === 'running' ? <PauseOffScreen><WorkingLabel strong text={line.task} activity={line.activity} /></PauseOffScreen> : (
          <View style={styles.still}>
            <View style={styles.mark}><Icon name={MARK[phase]} size={15} color={phase === 'done' ? success : phase === 'failed' ? error : muted} /></View>
            <Text style={[styles.task, { color: theme.tokens.text.primary }]} numberOfLines={1}>{line.task}</Text>
          </View>
        )}
      </View>
      {open ? null : (
        <Text style={[styles.summary, { color: phase === 'failed' ? error : phase === 'done' ? theme.tokens.text.secondary : muted }]} numberOfLines={1}>
          {lineSummary(line)}
        </Text>
      )}
      <AgentTime line={line} />
    </View>
  );
}

// Relógio à parte: o tique redesenha só o número.
function AgentTime({ line }: { line: AgentLine }) {
  const { theme } = useUnistyles();
  const live = line.phase === 'running' && line.startedAt !== null;
  const now = useNow(live) / 1000;
  const end = live ? now : line.endedAt;
  if (line.startedAt === null || end === null) return null;
  return <Text style={[styles.time, { color: theme.tokens.text.muted }]}>{formatElapsed(Math.max(0, end - line.startedAt))}</Text>;
}

/** O que a linha aberta mostra: a conclusão, as últimas ações e quem é o subagente. */
function AgentBody({ line }: { line: AgentLine }) {
  const { theme } = useUnistyles();
  const { onOpen } = useContext(AgentRunsContext);
  const muted = theme.tokens.text.muted;
  const last = line.steps.length - 1;
  return (
    <View style={styles.body}>
      {line.ending ? <Text style={[styles.ending, { color: line.phase === 'failed' ? theme.tokens.status.error : theme.tokens.text.primary }]}>{line.ending}</Text> : null}
      {line.steps.map((step, i) => (
        <Appear key={step.n} style={styles.step}>
          <View style={[styles.elbow, { borderColor: theme.tokens.border.default }]} />
          <Text style={[styles.stepText, { color: line.phase === 'running' && i === last ? theme.tokens.text.primary : muted }]} numberOfLines={1}>{step.text}</Text>
        </Appear>
      ))}
      <View style={styles.foot}>
        <Text style={[styles.who, { color: muted }]} numberOfLines={1}>
          {line.kind}
          {line.model ? <Text style={styles.model}>{` · ${line.model}`}</Text> : null}
          {line.calls !== null ? ` · ${callsLabel(line.calls)}` : ''}
        </Text>
        {onOpen ? (
          <Pressable
            onPress={() => onOpen(line.agentId, line.task)}
            hitSlop={8}
            style={({ pressed }) => [styles.chat, { borderColor: theme.tokens.border.default }, pressed && { backgroundColor: theme.tokens.accent.dim }]}
            accessibilityRole="button"
            accessibilityLabel={m.linked_children_open()}
            accessibilityHint={m.tool_abrir_agente()}
          >
            <Text style={[styles.chatText, { color: theme.tokens.accent.base }]}>{m.linked_children_open()}</Text>
            <Icon name="ChevronRight" size={12} color={theme.tokens.accent.base} />
          </Pressable>
        ) : null}
      </View>
    </View>
  );
}

const STEP = 24;

const styles = StyleSheet.create((theme) => ({
  running: { gap: theme.base.space[1.5], paddingVertical: theme.base.space[1] },
  box: { alignSelf: 'stretch', padding: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  group: { width: '100%', maxWidth: 860 },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44, paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm },
  title: { flexShrink: 0, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  facts: { flex: 1, minWidth: 0, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  outcome: { flexShrink: 0, fontSize: theme.base.text.xs },
  line: { borderRadius: theme.base.radius.sm },
  content: { flex: 1, minWidth: 0, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  lead: { width: '46%', minWidth: 0 },
  leadOpen: { flex: 1, minWidth: 0 },
  still: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minWidth: 0 },
  mark: { width: ORB, height: ORB, alignItems: 'center', justifyContent: 'center' },
  task: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  summary: { flex: 1, minWidth: 0, fontSize: theme.base.text.xs },
  time: { flexShrink: 0, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  body: { paddingLeft: theme.base.space[2] + ORB + theme.base.space[2], paddingRight: theme.base.space[2], paddingBottom: theme.base.space[2] },
  ending: { fontSize: theme.base.text.sm, lineHeight: 20, paddingBottom: theme.base.space[1] },
  step: { height: STEP, paddingLeft: theme.base.space[4], justifyContent: 'center' },
  // O traço sobe até o meio da ação de cima.
  elbow: { position: 'absolute', left: 3, top: -STEP / 2, width: 9, height: STEP, borderLeftWidth: 1, borderBottomWidth: 1, borderBottomLeftRadius: theme.base.radius.xs },
  stepText: { fontSize: theme.base.text.xs },
  foot: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2], paddingTop: theme.base.space[1.5] },
  who: { flexShrink: 1, fontSize: theme.base.text.xxs },
  model: { fontFamily: theme.base.fontMono },
  chat: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], minHeight: 28, paddingHorizontal: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.sm },
  chatText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  runningLine: { height: 2, borderRadius: 1, overflow: 'hidden' },
  runningGlow: { position: 'absolute', top: 0, bottom: 0, left: 0 },
  fill: { flex: 1 },
  error: { ...theme.type.caption },
  retry: { minHeight: 44, minWidth: 44, justifyContent: 'center', alignSelf: 'flex-start' },
}));
