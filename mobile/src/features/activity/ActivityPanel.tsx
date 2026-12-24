import { useCallback, useContext, useEffect, useMemo, useReducer, useRef, useState, type ReactElement } from 'react';
import { AccessibilityInfo, ActivityIndicator, Pressable, ScrollView, Text, View } from 'react-native';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  codexSubagentActivityKey, codexSubagentState, formatElapsed, getSubagents, getWorkflow, getWorkflowAgent, getWorkflows, isCodexAgentSpawn, modelDisplay,
  projectCodexSubagent, projectSubagentActivity, stopTask, subagentRunTitle,
} from '@hangar/core';
import type { AgentRun, CodexCommand, ShellVivo, SubagentRun, WorkflowDetail, WorkflowAgentDetail, WorkflowSummary } from '@hangar/core';
import { chatStore } from '../../stores/chat';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { isBenchSession } from '../bench/listedSessions';
import { useActivity } from './useActivity';
import { ActivityTimeout, useActivityRequest } from './useActivityRequest';
import { TaskRows } from './TaskRows';
import { WorkflowList } from './WorkflowList';
import { WorkflowDetailView } from './WorkflowDetailView';
import { AgentDetailView } from './AgentDetailView';
import { agentIdentities, agentModel, matchAgentSubagent, runningSubsApart, SUBAGENT_CLOCK_MS, subagentParents, subagentStatus } from './agentModel';
import { useNow } from '../../ui/useNow';
import { SubagentLive, subagentProblemText } from './SubagentLive';
import * as m from '@hangar/core/src/paraglide/messages';
import { failedLabel } from '../../chat/tools/fold';
import { superficie } from '../../theme/superficie';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { Icon, type IconName } from '../../ui/Icon';
import { ScrollWatch, useScrollWatch } from '../../ui/onScreen';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useAparencia } from '../../stores/aparencia';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { CodexCommands } from './CodexCommands';
import { Card, CountPill, LiveDot, Section } from './ActivityParts';
import { DetailLayer, useDetailSlide } from './DetailLayer';
import { ScreenHeader } from './ScreenHeader';
import { EndedRow, roleOf, RunningCards, type EndedItem, type RunningItem } from './SubagentRows';
import { useArrivals } from './useArrivals';

type Level = 'list' | 'workflow' | 'agent' | 'subagent';
const EMPTY_SHELLS: ShellVivo[] = [];
const EMPTY_COMMANDS: CodexCommand[] = [];
// O 202 do servidor não prova a parada: só a tarefa sumir da lista. Sem isso neste prazo, a linha volta.
const STOP_CONFIRM_MS = 15_000;

interface Props {
  serverId: string;
  name: string;
  focused: boolean;
  /** Subagente cuja conversa já nasce aberta; voltar leva à lista. */
  openAgent?: string;
  openTitle?: string;
  onBackRequest?: (handler: () => boolean) => void;
  onClose?: () => void;
}

export function ActivityPanel({ serverId, name, focused, openAgent: requestedAgent, openTitle = '', onBackRequest, onClose }: Props) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const readActivity = useActivityRequest();
  const listKey = JSON.stringify([serverId, name]);

  const chat = chatStore(serverId, name);
  const events = chat.use((s) => s.events);
  const eventsRevision = chat.use((s) => s.eventsRevision);
  // Processos vivos lidos do sistema pelo backend (vêm no `state` do stream que o chat já mantém).
  const processos = chat.use((s) => s.stateEvent?.shells) ?? EMPTY_SHELLS;
  const commands = chat.use((s) => s.stateEvent?.codex_commands) ?? EMPTY_COMMANDS;
  const nativeStates = chat.use((s) => s.stateEvent?.codex_subagents);
  const guest = useSessions(state => state.rows.find(row => row.serverId === serverId && row.name === name)?.guest_kind === 'pair');
  const readOnly = useSessions(state => isBenchSession(state, serverId, name)) || guest;
  const provider = useSessions(state => state.rows.find(row => row.serverId === serverId && row.name === name)?.provider);
  const transcriptActivity = useActivity(events, eventsRevision);
  const agentIds = useMemo(() => agentIdentities(events), [events, eventsRevision]);
  // Relógio do "há N" dos shells enquanto o painel está visível.
  const agora = useNow(focused, SUBAGENT_CLOCK_MS) / 1000;

  const server = useServers((s: any) => s.servers.find((x: any) => x.id === serverId) ?? null);

  const [level, setLevel] = useState<Level>('list');
  const [runId, setRunId] = useState<string | null>(null);
  const [list, setList] = useState<{ key: string; workflows: WorkflowSummary[]; subs: SubagentRun[]; workflowLoading: boolean; subLoading: boolean; workflowError: string; subError: string }>({ key: listKey, workflows: [], subs: [], workflowLoading: true, subLoading: true, workflowError: '', subError: '' });
  const currentList = list.key === listKey;
  const workflows = currentList ? list.workflows : [];
  const subs = useMemo(() => currentList ? list.subs.map(run => projectCodexSubagent(run, nativeStates)) : [], [currentList, list.subs, nativeStates]);
  const nativeSubagents = nativeStates !== undefined || events.some(event => event.kind === 'tool_use' && isCodexAgentSpawn(event.tool_name ?? ''))
    || subs.some(sub => !!sub.agentPath);
  const nativeIds = codexSubagentActivityKey(nativeStates);
  const activity = useMemo(() => projectSubagentActivity(transcriptActivity, subs, agentIds, nativeStates), [transcriptActivity, subs, agentIds, nativeStates]);
  const listLoading = !currentList || ((list.workflowLoading || list.subLoading) && workflows.length === 0 && subs.length === 0);
  const workflowListError = currentList ? list.workflowError : '';
  const subError = currentList ? list.subError : '';
  const [olderOpen, setOlderOpen] = useState(false);
  // Claude Desktop: subagentes e shells numa seção só, e os terminados atrás de uma linha.
  const desktop = useAparencia((s) => s.ferramentas) === 'claudeDesktop';
  const [finishedOpen, setFinishedOpen] = useState(false);
  // Uma tarefa está parando enquanto tem prazo de confirmação; o mapa é a fonte, e mudá-lo pede um render.
  const stopTimers = useRef(new Map<string, ReturnType<typeof setTimeout>>());
  const [, rerender] = useReducer((n: number) => n + 1, 0);
  const [wfLoading, setWfLoading] = useState(false);
  const [detail, setDetail] = useState<WorkflowDetail | null>(null);
  const [agentDetail, setAgentDetail] = useState<WorkflowAgentDetail | null>(null);
  const [agentLoading, setAgentLoading] = useState(false);
  // Separado de `detail === null`: sem isto, "a rede caiu" e "esse run não existe" mostravam a
  // mesma frase, e quem estava com a conexão instável ficava lendo que o run tinha sumido.
  const [wfError, setWfError] = useState('');
  const [agentError, setAgentError] = useState('');
  // Qual agente está aberto: o "tentar de novo" precisa saber o que recarregar, e `subAgentId` é
  // de outro nível da navegação (subagente), não deste.
  const [agentAberto, setAgentAberto] = useState<string | null>(null);
  const [subAgentId, setSubAgentId] = useState<string | null>(null);
  const [subTitle, setSubTitle] = useState('');
  const requested = useRef(requestedAgent);
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused) || !focused;
  const scrollWatch = useScrollWatch();
  const genWf = useRef(0);
  const genAgent = useRef(0);
  const genList = useRef(0);
  const genSubs = useRef(0);
  const subsTimedOut = useRef(false);

  const subRequest = useRef<{ generation: number; rerun: boolean } | null>(null);

  const refreshSubs = useCallback(async (invalidate = true): Promise<void> => {
    if (!server) return;
    if (!invalidate && subsTimedOut.current) return;
    if (invalidate) subsTimedOut.current = false;
    const generation = genList.current;
    if (subRequest.current?.generation === generation) {
      if (invalidate) {
        genSubs.current += 1;
        subRequest.current.rerun = true;
      }
      return;
    }
    const request = { generation, rerun: false };
    subRequest.current = request;
    const subGeneration = ++genSubs.current;
    try {
      const subs = await readActivity(getSubagents(name, server));
      if (generation !== genList.current || subGeneration !== genSubs.current) return;
      setList((current) => ({ ...current, subs, subLoading: false, subError: '' }));
    } catch (error) {
      if (generation !== genList.current || subGeneration !== genSubs.current) return;
      subsTimedOut.current = error instanceof ActivityTimeout;
      setList((current) => ({ ...current, subLoading: false, subError: error instanceof ActivityTimeout ? error.message : m.atividade_erro_subagentes() }));
    } finally {
      if (subRequest.current === request) {
        subRequest.current = null;
        if (request.rerun && generation === genList.current) void refreshSubs();
      }
    }
  }, [listKey, name, server, readActivity]);

  const workflowRequest = useRef<number | null>(null);
  const fetchAll = useCallback(async () => {
    // Sem o servidor da rota (lista ainda carregando ou máquina removida) não pergunta ao ativo.
    if (!server) return;
    const generation = genList.current;
    const subRefresh = refreshSubs();
    if (workflowRequest.current === generation) return subRefresh;
    workflowRequest.current = generation;
    await Promise.all([
      readActivity(getWorkflows(name, server)).then(
        (workflows) => {
          if (generation === genList.current) setList((current) => ({ ...current, workflows, workflowLoading: false, workflowError: '' }));
        },
        (error) => {
          if (generation === genList.current) setList((current) => ({ ...current, workflowLoading: false, workflowError: error instanceof ActivityTimeout ? error.message : m.atividade_erro_run() }));
        },
      ).finally(() => {
        if (workflowRequest.current === generation) workflowRequest.current = null;
      }),
      subRefresh,
    ]);
  }, [name, refreshSubs, server, readActivity]);

  useEffect(() => {
    genList.current += 1;
    setList({ key: listKey, workflows: [], subs: [], workflowLoading: true, subLoading: true, workflowError: '', subError: '' });
    // O servidor pode chegar depois da tela e refazer isto: quem já voltou à lista não é levado de novo.
    const agent = requested.current;
    setLevel(agent ? 'subagent' : 'list');
    setRunId(null);
    setDetail(null);
    setAgentDetail(null);
    setSubAgentId(agent ?? null);
    setSubTitle(agent ? openTitle : '');
    setOlderOpen(false);
    void fetchAll();
    return () => { genList.current += 1; };
  }, [fetchAll, name, serverId]);

  const agentSignature = JSON.stringify(transcriptActivity.agents.filter((agent) => agent.kind === 'agent').map((agent) => [agent.id, agent.running]));
  const previousAgents = useRef({ key: listKey, signature: agentSignature });
  useEffect(() => {
    const previous = previousAgents.current;
    previousAgents.current = { key: listKey, signature: agentSignature };
    if (previous.key === listKey && previous.signature !== agentSignature) void refreshSubs();
  }, [agentSignature, listKey, refreshSubs]);

  const previousNativeIds = useRef(nativeIds);
  useEffect(() => {
    const changed = previousNativeIds.current !== nativeIds;
    previousNativeIds.current = nativeIds;
    if (changed && nativeSubagents) void refreshSubs();
  }, [nativeIds, nativeSubagents, refreshSubs]);
  useEffect(() => {
    if (!focused || level !== 'list' || nativeSubagents) return;
    const timer = setInterval(() => void refreshSubs(false), 5_000);
    return () => clearInterval(timer);
  }, [focused, level, nativeSubagents, refreshSubs]);

  // O TaskStop do Claude só para tarefa de fundo: o Agent de primeiro plano recusaria em silêncio.
  const backgroundCalls = useMemo(() => new Set(events.filter((event) => event.kind === 'tool_use' && event.tool_name === 'Agent'
    && event.tool_input?.['run_in_background'] === true).map((event) => event.tool_use_id)), [events, eventsRevision]);
  // Casar agente e subagente compara prompts inteiros: uma vez por agente, e o id da tarefa junto.
  const agentInfo = useMemo(() => {
    const byAgent = new Map<AgentRun, { sub: SubagentRun | undefined; taskId: string | undefined }>();
    const stoppable = new Set<string>();
    for (const call of backgroundCalls) {
      const id = call && agentIds.get(call);
      if (id) stoppable.add(id);
    }
    for (const a of activity.agents) {
      const sub = matchAgentSubagent(subs, a, agentIds);
      // Só o id do lançamento: o casamento por prompt pode achar uma execução anterior de prompt igual.
      const taskId = backgroundCalls.has(a.id) ? a.agentId ?? agentIds.get(a.id) : undefined;
      if (taskId) stoppable.add(taskId);
      byAgent.set(a, { sub, taskId });
    }
    const parentRunning = subagentParents(activity.agents, (a) => byAgent.get(a)?.sub);
    return { byAgent, parentRunning, stoppable };
  }, [activity, subs, agentIds, backgroundCalls]);

  const { subRows, runningAgents, runningSubs, runningIds } = useMemo(() => {
    const subRows = subs.map((run) => ({
      run,
      status: subagentStatus(run, agentInfo.parentRunning.get(run.agentId) ?? null, agora * 1000),
      at: Date.parse(run.endedAt ?? '') || Date.parse(run.updatedAt) || run.mtime * 1000,
    }));
    const runningAgents = activity.agents.filter((a) => {
      if (a.kind !== 'agent' || !a.running) return false;
      const sub = agentInfo.byAgent.get(a)?.sub;
      if (nativeSubagents && codexSubagentState(nativeStates, a.agentId ?? agentIds.get(a.id), a.agentPath)?.state !== 'running' && sub?.state !== 'running') return false;
      return !sub || subRows.find((row) => row.run.agentId === sub.agentId)?.status === 'running';
    });
    const shown = new Set(runningAgents.map((a) => agentInfo.byAgent.get(a)?.sub?.agentId));
    const runningSubs = runningSubsApart(subRows, shown);
    const runningIds = [...shown, ...runningSubs.map((row) => row.run.agentId)].filter((id): id is string => id !== undefined);
    return { subRows, runningAgents, runningSubs, runningIds };
  }, [subs, activity, agentInfo, agora, nativeSubagents, nativeStates, agentIds]);
  const uncertainSubs = subRows.filter((row) => row.status === 'silent' || row.status === 'unknown');
  const finishedSubs = subRows.filter((row) => row.status === 'finished' || row.status === 'failed');
  const midnight = new Date(agora * 1000).setHours(0, 0, 0, 0);
  const olderSubs = finishedSubs.filter((row) => row.at < midnight);
  const recentSubs = finishedSubs.filter((row) => !(row.at < midnight));
  const runningCount = runningAgents.length + runningSubs.length;
  const shellsVivos = useMemo(() => activity.shells.filter((s2) => s2.running), [activity]);
  const ha = (desde: number) => m.atividade_shell_ha({ t: formatElapsed(agora - desde) });
  const paiRodando = subAgentId ? agentInfo.parentRunning.get(subAgentId) ?? null : null;
  const shownModel = (model: string | null | undefined) => (model ? modelDisplay(provider, model) : '');
  const arrived = useArrivals(listKey, runningIds, finishedSubs.map(({ run }) => run.agentId));

  /** Ainda rodando, o ■ de quem pode parar; parando, a linha continua dizendo isso mesmo se o estado ficar ilegível. */
  function stopping(taskId: string | undefined, title: string) {
    const busy = !!taskId && stopTimers.current.has(taskId);
    return { stopping: busy, trailing: busy ? <Text style={[styles.stopping, { color: theme.tokens.text.muted }]} accessibilityLiveRegion="polite">{m.atividade_parando()}</Text> : stopButton(taskId, title) };
  }

  const problemOf = (run: SubagentRun) => [run.ilegivel ? m.atividade_sub_ilegivel() : '', run.problema ? subagentProblemText(run.problema) : ''].filter(Boolean).join(' · ');

  function runningItems(): RunningItem[] {
    const since = (iso: string | undefined, fallback?: number) => { const at = Date.parse(iso ?? ''); return Number.isFinite(at) ? at / 1000 : fallback ?? null; };
    return [
      ...runningAgents.map((a): RunningItem => {
        const info = agentInfo.byAgent.get(a);
        const sub = info?.sub;
        return { key: a.id, title: a.description, role: roleOf(a.subagentType ?? sub?.agentType), model: shownModel(agentModel(a, sub)), since: since(sub?.startedAt, a.ts),
          run: sub, problem: sub ? problemOf(sub) : '', onOpen: sub ? (title) => openSubagent(sub, title) : undefined, ...stopping(info?.taskId, a.description) };
      }),
      ...runningSubs.map(({ run }): RunningItem => {
        const title = subagentRunTitle(run);
        return { key: run.agentId, title, role: roleOf(run.agentType), model: shownModel(run.model), since: since(run.startedAt), run, problem: problemOf(run),
          onOpen: (shown) => openSubagent(run, shown), ...stopping(agentInfo.stoppable.has(run.agentId) ? run.agentId : undefined, title) };
      }),
    ];
  }

  function endedRows(rows: typeof subRows) {
    return rows.map(({ run, status, at }, i) => {
      const title = subagentRunTitle(run);
      const item: EndedItem = { run, title, model: shownModel(run.model), outcome: status === 'finished' ? 'ok' : status === 'failed' ? 'failed' : 'unsure', at, midnight,
        note: status === 'silent' ? m.atividade_sem_noticia({ t: formatElapsed(agora - at / 1000) }) : run.ilegivel ? m.atividade_sub_ilegivel() : '',
        problem: run.problema ? subagentProblemText(run.problema) : '', arrived: arrived.has(run.agentId), onOpen: () => openSubagent(run, title),
        ...stopping(stopTimers.current.has(run.agentId) ? run.agentId : undefined, title) };
      return <EndedRow key={run.agentId} item={item} divided={i > 0} />;
    });
  }

  // ■ só no Claude: o servidor recusa o resto (`erro_parar_so_claude`), e o Codex tem os comandos dele.
  const canStop = !readOnly && !nativeSubagents && (!provider || provider === 'claude');
  const liveTaskIds = useMemo(() => new Set([
    ...runningAgents.map((a) => agentInfo.byAgent.get(a)?.taskId),
    ...runningSubs.map(({ run }) => run.agentId),
    ...shellsVivos.map((s2) => s2.taskId),
  ].filter((id): id is string => typeof id === 'string')), [runningAgents, runningSubs, shellsVivos, agentInfo]);
  // Lista recarregando vem vazia: a tarefa sumir dela só prova a parada com os subagentes lidos.
  // Lista que falhou também vem vazia: sumir dela não prova que a tarefa parou.
  const subsReady = currentList && !list.subLoading && !list.subError;

  const endStop = useCallback((taskId: string) => {
    if (!stopTimers.current.has(taskId)) return;
    clearTimeout(stopTimers.current.get(taskId));
    stopTimers.current.delete(taskId);
    rerender();
  }, []);
  // A tarefa terminou ou saiu da lista: a parada se confirmou e a linha some com ela.
  useEffect(() => {
    for (const taskId of [...stopTimers.current.keys()]) {
      if (liveTaskIds.has(taskId)) continue;
      // Shell: o fim lido no transcript basta, sem depender da lista de subagentes.
      if (activity.shells.some((s2) => s2.taskId === taskId && !s2.running)) { endStop(taskId); continue; }
      if (!subsReady) continue;
      // Subagente que só ficou silencioso ou ilegível segue listado e não parou.
      const row = subRows.find((item) => item.run.agentId === taskId);
      if (!row || row.status === 'finished' || row.status === 'failed') endStop(taskId);
    }
  }, [liveTaskIds, subsReady, subRows, activity, endStop]);
  useEffect(() => () => {
    for (const timer of stopTimers.current.values()) clearTimeout(timer);
    stopTimers.current.clear();
  }, [listKey]);

  async function stop(taskId: string) {
    if (!server || stopTimers.current.has(taskId)) return;
    haptic.selection();
    const timer = setTimeout(() => {
      endStop(taskId);
      toast.erro(m.atividade_parar_sem_confirmacao());
    }, STOP_CONFIRM_MS);
    stopTimers.current.set(taskId, timer);
    rerender();
    // A região ao vivo não anuncia texto recém-montado com garantia; o anúncio explícito vale nos dois sistemas.
    AccessibilityInfo.announceForAccessibility(m.atividade_parando());
    try {
      await stopTask(name, taskId, server);
    } catch (error) {
      // O prazo é a identidade da tentativa: recusa atrasada de uma anterior não encerra a atual.
      if (stopTimers.current.get(taskId) !== timer) return;
      endStop(taskId);
      toast.erro(error instanceof Error ? error.message : String(error));
    }
  }

  function taskRow(key: string, icon: IconName, title: string, since: number | null, onPress?: () => void, taskId?: string) {
    const stopping = !!taskId && stopTimers.current.has(taskId);
    return (
      <View key={key} style={styles.taskRow}>
        <Pressable onPress={onPress} disabled={!onPress} style={styles.taskOpen}
          accessibilityRole={onPress ? 'button' : undefined} accessibilityLabel={title}
          accessibilityState={stopping ? { busy: true } : undefined}>
          <Icon name={icon} size={16} color={theme.tokens.text.muted} />
          <Text style={[styles.taskName, { color: theme.tokens.text.primary }]} numberOfLines={1}>{title}</Text>
          {stopping ? <Text style={[styles.taskTime, { color: theme.tokens.text.muted }]} accessibilityLiveRegion="polite">{m.atividade_parando()}</Text>
            : since !== null && Number.isFinite(since) ? <Text style={[styles.taskTime, { color: theme.tokens.text.muted }]}>{formatElapsed(agora - since)}</Text> : null}
        </Pressable>
        {stopButton(taskId, title)}
      </View>
    );
  }

  // ■ de uma tarefa rodando; parando, nenhum: quem diz "Parando…" é a linha.
  function stopButton(taskId: string | undefined, title: string) {
    if (!canStop || !taskId || stopTimers.current.has(taskId)) return null;
    return (
      <Pressable onPress={() => void stop(taskId)} style={styles.stop} accessibilityRole="button"
        accessibilityLabel={`${m.atividade_desktop_parar()}: ${title}`}>
        <View style={[styles.stopGlyph, { backgroundColor: theme.tokens.text.primary }]} />
      </Pressable>
    );
  }

  /** Linha de comando no cartão, com o ■ ou o "Parando…" à direita. */
  function withStop(row: ReactElement, key: string, divided: boolean, taskId: string | undefined, title: string) {
    const { stopping: busy, trailing } = stopping(taskId, title);
    return (
      <View key={key} style={[styles.taskRow, divided && { borderTopWidth: 1, borderTopColor: theme.tokens.border.subtle }]} accessibilityState={busy ? { busy: true } : undefined}>
        <View style={styles.grow}>{row}</View>
        {trailing}
      </View>
    );
  }

  const finishedList = (
    <>
      {recentSubs.length > 0 ? <Card quiet>{endedRows(recentSubs)}</Card> : null}
      {olderSubs.length > 0 ? (
        <>
          <Pressable onPress={() => setOlderOpen((value) => !value)} accessibilityRole="button" accessibilityLabel={m.atividade_grupo_antigos({ n: olderSubs.length })}
            accessibilityState={{ expanded: olderOpen }}
            style={({ pressed }) => [styles.olderToggle, { borderColor: theme.tokens.border.subtle, backgroundColor: pressed ? theme.tokens.bg.hover : superficie(theme, 0.4) }]}>
            <DisclosureChevron open={olderOpen} size={15} color={theme.tokens.text.muted} />
            <Text style={[styles.olderLabel, { color: theme.tokens.text.secondary }]}>{m.activity_section_older()}</Text>
            <CountPill>{olderSubs.length}</CountPill>
          </Pressable>
          {olderOpen ? <Animated.View entering={reduced ? undefined : FadeIn.duration(180)}><Card quiet>{endedRows(olderSubs)}</Card></Animated.View> : null}
        </>
      ) : null}
    </>
  );

  async function openWorkflow(rid: string) {
    const g = ++genWf.current;
    setRunId(rid);
    setLevel('workflow');
    slide.show();
    setDetail(null);
    setWfLoading(true);
    setWfError('');
    try {
      const d = await readActivity(getWorkflow(name, rid, server));
      if (g !== genWf.current) return;
      setDetail(d);
    } catch (error) {
      if (g !== genWf.current) return;
      setDetail(null);
      setWfError(error instanceof ActivityTimeout ? error.message : m.atividade_erro_run());
    } finally {
      if (g === genWf.current) setWfLoading(false);
    }
  }

  async function openAgent(agentId: string | null) {
    if (!runId || !agentId) return;
    const g = ++genAgent.current;
    setLevel('agent');
    setAgentAberto(agentId);
    setAgentDetail(null);
    setAgentLoading(true);
    setAgentError('');
    try {
      const d = await readActivity(getWorkflowAgent(name, runId, agentId, server));
      if (g !== genAgent.current) return;
      setAgentDetail(d);
    } catch (error) {
      if (g !== genAgent.current) return;
      setAgentDetail(null);
      setAgentError(error instanceof ActivityTimeout ? error.message : m.atividade_erro_run());
    } finally {
      if (g === genAgent.current) setAgentLoading(false);
    }
  }

  function openSubagent(sub: SubagentRun, title: string) {
    setSubTitle(title);
    setSubAgentId(sub.agentId);
    setLevel('subagent');
    slide.show();
  }

  const back = useCallback(() => {
    if (level === 'subagent') {
      requested.current = undefined;
      setSubAgentId(null);
      setSubTitle('');
      setLevel('list');
      if (!nativeSubagents) void refreshSubs();
      return;
    }
    if (level === 'agent') {
      setLevel('workflow');
      setAgentDetail(null);
      return;
    }
    if (level === 'workflow') {
      setLevel('list');
      setDetail(null);
      setRunId(null);
    }
  }, [level, refreshSubs, nativeSubagents]);

  // Dentro da folha o detalhe desliza; na coluna do tablet, sobre vidro, ele só troca de lugar com a lista.
  const sliding = !!onClose;
  const slide = useDetailSlide({ open: !!requestedAgent, sliding, onClosed: back });
  const { hide, place } = slide;
  // Com o mesmo gatilho da carga acima, que devolve a tela à lista ou ao subagente pedido.
  useEffect(() => { place(!!requested.current); }, [fetchAll, name, serverId, place]);
  // O agente de um workflow volta para o workflow, sem sair do detalhe.
  const goBack = useCallback(() => { if (level === 'agent') back(); else hide(); }, [back, hide, level]);
  const covered = level !== 'list';

  useEffect(() => {
    onBackRequest?.(() => {
      if (level === 'list') return false;
      goBack();
      return true;
    });
    return () => onBackRequest?.(() => false);
  }, [goBack, level, onBackRequest]);

  const openedSub = subAgentId ? subs.find((run) => run.agentId === subAgentId) : undefined;
  const headerTitle = level === 'subagent' ? subTitle || m.atividade_subagente() : level === 'workflow' ? (detail?.name ?? m.atividade_workflow()) : (agentDetail?.label ?? m.atividade_agente());
  const headerSubtitle = level === 'subagent' ? [roleOf(openedSub?.agentType), shownModel(openedSub?.model)].filter(Boolean).join(' · ') || m.atividade_subagente() : '';
  const wfBadge = level === 'workflow' && detail ? detail.status : null;
  const failedCount = recentSubs.filter((row) => row.status === 'failed').length;
  // "Nenhum rodando" fala dos subagentes: com um comando ou workflow rodando, a frase enganaria.
  const othersRunning = shellsVivos.length + processos.length + commands.length > 0 || workflows.some((w) => w.running);
  const summary = [
    runningCount > 0 ? <Text key="running" style={[styles.summary, styles.summaryLive, { color: theme.tokens.text.primary }]}>{m.activity_running_count({ n: runningCount })}</Text>
      : finishedSubs.length > 0 && !othersRunning ? <Text key="running" style={[styles.summary, { color: theme.tokens.text.muted }]}>{m.activity_running_none()}</Text> : null,
    finishedSubs.length > 0 ? <Text key="finished" style={[styles.summary, { color: theme.tokens.text.muted }]}>
      {finishedSubs.length === 1 ? m.activity_finished_count_1() : m.activity_finished_count({ n: finishedSubs.length })}</Text> : null,
    failedCount > 0 ? <Text key="failed" style={[styles.summary, { color: theme.tokens.status.error }]}>{failedLabel(failedCount)}</Text> : null,
  ].filter((part) => part !== null);
  const listHeader = <ScreenHeader title={m.ctx_atividade()} onClose={onClose} subtitle={summary.length ? (
    <>
      {runningCount > 0 ? <LiveDot /> : null}
      {summary.flatMap((part, i) => (i ? [<Text key={`dot-${i}`} style={[styles.summary, { color: theme.tokens.text.muted }]}>·</Text>, part] : [part]))}
    </>
  ) : undefined} />;
  const detailHeader = <ScreenHeader title={headerTitle} onBack={goBack} onClose={onClose}
    subtitle={headerSubtitle ? <Text style={[styles.summary, { color: theme.tokens.text.muted }]} numberOfLines={1}>{headerSubtitle}</Text> : undefined}
    badge={wfBadge ? <Text style={[styles.wfStatus, { color: wfBadge === 'completed' ? theme.tokens.status.success : wfBadge === 'running' ? theme.tokens.accent.base : theme.tokens.text.secondary }]}>{wfBadge}</Text> : undefined} />;

  if (!server) {
    return (
      <View collapsable={false} style={styles.root}>
        {listHeader}
        <Text style={[styles.error, { color: theme.tokens.status.error }]}>{m.compare_servidor_nao_encontrado()}</Text>
      </View>
    );
  }

  return (
    // Nenhuma lista que rola no caminho dos primeiros filhos: a folha do iOS adota a que achar ali e a estica por cima do resto.
    <View collapsable={false} style={styles.root} onLayout={slide.onLayout}>
      <Animated.View style={[styles.screen, slide.list, covered && !sliding && styles.gone]} aria-hidden={covered}>
        <WorkingMarkPaused.Provider value={paused || covered}>
        <ScrollWatch.Provider value={scrollWatch.value}>
          {listHeader}
          <ScrollView style={styles.scroll} contentContainerStyle={[styles.body, { paddingBottom: insets.bottom + theme.base.space[4] }]} contentInsetAdjustmentBehavior="never" showsVerticalScrollIndicator={false}
            onScroll={scrollWatch.onScroll} scrollEventThrottle={100}>
            {workflows.length > 0 ? <WorkflowList workflows={workflows} onSelect={openWorkflow} /> : null}
            {listLoading ? (
              <View style={styles.center}>
                <ActivityIndicator color={theme.tokens.text.muted} />
                <Text style={[styles.muted, { color: theme.tokens.text.muted }]}>{m.comum_carregando()}</Text>
              </View>
            ) : null}

            {desktop && (runningCount > 0 || shellsVivos.length > 0 || finishedSubs.length > 0) ? (
              <Section title={m.atividade_desktop_titulo()}>
                {runningAgents.map((a) => {
                  const info = agentInfo.byAgent.get(a);
                  const sub = info?.sub;
                  return taskRow(a.id, 'Diamond', a.description, sub ? Date.parse(sub.startedAt) / 1000 : null, sub ? () => openSubagent(sub, a.description) : undefined,
                    info?.taskId);
                })}
                {runningSubs.map(({ run }) => taskRow(run.agentId, 'Diamond', subagentRunTitle(run), Date.parse(run.startedAt) / 1000, () => openSubagent(run, subagentRunTitle(run)),
                  agentInfo.stoppable.has(run.agentId) ? run.agentId : undefined))}
                {shellsVivos.map((s2) => taskRow(s2.id, 'Terminal', s2.description || s2.rotulo, s2.ts ?? null, undefined, s2.taskId))}
                {finishedSubs.length > 0 ? (
                  <Pressable onPress={() => setFinishedOpen((value) => !value)} style={styles.taskOpen} accessibilityRole="button"
                    accessibilityLabel={m.atividade_desktop_finalizadas({ n: finishedSubs.length })} accessibilityState={{ expanded: finishedOpen }}>
                    <Icon name="Diamond" size={16} color={theme.tokens.text.muted} />
                    <Text style={[styles.taskName, { color: theme.tokens.text.secondary }]}>{m.atividade_desktop_finalizadas({ n: finishedSubs.length })}</Text>
                  </Pressable>
                ) : null}
                {finishedOpen ? finishedList : null}
              </Section>
            ) : null}

            {!desktop && runningCount > 0 ? (
              <Section title={m.activity_section_running()} count={runningCount} label={m.atividade_grupo_rodando({ n: runningCount })}>
                <RunningCards items={runningItems()} />
              </Section>
            ) : null}

            {uncertainSubs.length > 0 ? (
              <Section title={m.atividade_subagentes()}>
                <Card>{endedRows(uncertainSubs)}</Card>
              </Section>
            ) : null}

            {!desktop && finishedSubs.length > 0 ? (
              <Section title={m.activity_section_finished()} count={finishedSubs.length} label={m.atividade_grupo_terminados({ n: finishedSubs.length })}>
                {finishedList}
              </Section>
            ) : null}

            {/* Shells de fundo que ainda rodam: o terminal diz "N shells still running", aqui diz qual.
                Sem toque: a saída de cada um volta pro chat quando ele termina. */}
            {!desktop && shellsVivos.length > 0 ? (
              <Section title={m.atividade_shells()} count={shellsVivos.length}>
                <Card>
                  {shellsVivos.map((s2, i) => withStop(
                    <View style={styles.shell} accessible accessibilityLabel={s2.command}>
                      <ActivityIndicator size="small" color={theme.tokens.accent.base} />
                      <View style={styles.shellBody}>
                        <Text style={[styles.shellCmd, { color: theme.tokens.text.primary }]} numberOfLines={2}>{s2.rotulo}</Text>
                        {s2.description || s2.ts ? (
                          <Text style={[styles.shellMeta, { color: theme.tokens.text.muted }]} numberOfLines={1}>
                            {[s2.description, s2.ts ? ha(s2.ts) : ''].filter(Boolean).join(' · ')}
                          </Text>
                        ) : null}
                      </View>
                    </View>,
                    s2.id, i > 0, s2.taskId, s2.description || s2.rotulo,
                  ))}
                </Card>
              </Section>
            ) : null}

            {/* Processos vivos agora, lidos do sistema: pega o que o transcript não sabe (comando de
                subagente, de antes de um /clear). É o que explica a sessão parada com shell pendurado. */}
            {processos.length > 0 ? (
              <Section title={m.atividade_processos()} count={processos.length}>
                <Card>
                  {processos.map((p, i) => withStop(
                    <View style={styles.shell} accessible accessibilityLabel={p.cmd}>
                      <ActivityIndicator size="small" color={theme.tokens.accent.base} />
                      <View style={styles.shellBody}>
                        <Text style={[styles.shellCmd, { color: theme.tokens.text.primary }]} numberOfLines={2}>{p.cmd}</Text>
                        <Text style={[styles.shellMeta, { color: theme.tokens.text.muted }]} numberOfLines={1}>
                          pid {p.pid}{p.desde ? ` · ${ha(p.desde)}` : ''}
                        </Text>
                      </View>
                    </View>,
                    String(p.pid), i > 0, undefined, p.cmd,
                  ))}
                </Card>
              </Section>
            ) : null}

            <CodexCommands key={listKey} commands={commands} name={name} serverId={serverId} server={server} readOnly={readOnly} />
            {activity.tasks.length > 0 ? <TaskRows tasks={activity.tasks} /> : null}
            {workflowListError ? <Text style={[styles.err, { color: theme.tokens.status.warning }]} accessibilityRole="alert">{workflowListError}</Text> : null}
            {subError ? <Text style={[styles.err, { color: theme.tokens.status.warning }]} accessibilityRole="alert">{subError}</Text> : null}
            {workflowListError || subError ? (
              <Pressable onPress={() => void fetchAll()} style={styles.retry} accessibilityRole="button">
                <Text style={[styles.muted, { color: theme.tokens.accent.base }]}>{m.sync_retry()}</Text>
              </Pressable>
            ) : null}
            {!listLoading && !workflowListError && !subError && workflows.length === 0 && activity.tasks.length === 0 && runningAgents.length === 0 && subs.length === 0 && shellsVivos.length === 0 && processos.length === 0 && commands.length === 0 ? <Text style={[styles.empty, { color: theme.tokens.text.muted }]}>{m.atividade_vazio()}</Text> : null}
          </ScrollView>
        </ScrollWatch.Provider>
        </WorkingMarkPaused.Provider>
      </Animated.View>
      {covered ? (
        <DetailLayer slide={slide} swipe={sliding && level !== 'agent'} opaque={sliding}>
          <WorkingMarkPaused.Provider value={paused}>
          {detailHeader}
          <View style={[styles.detail, level !== 'subagent' && styles.detailPadded, { paddingBottom: insets.bottom }]}>
            {level === 'workflow' ? (
              <WorkflowDetailView
                detail={detail}
                loading={wfLoading}
                onAgent={openAgent}
                erro={wfError}
                onTentar={() => runId && openWorkflow(runId)}
              />
            ) : level === 'agent' ? (
              <AgentDetailView
                detail={agentDetail}
                loading={agentLoading}
                erro={agentError}
                onTentar={() => openAgent(agentAberto)}
              />
            ) : subAgentId ? (
              <SubagentLive key={`${serverId}::${name}::${subAgentId}`} server={server} sessionName={name} agentId={subAgentId} paiRodando={paiRodando} states={nativeStates} readOnly={readOnly} />
            ) : (
              <View style={styles.center}>
                <Text style={[styles.muted, { color: theme.tokens.text.muted }]}>{m.atividade_sem_transcript()}</Text>
              </View>
            )}
          </View>
          </WorkingMarkPaused.Provider>
        </DetailLayer>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  root: { flex: 1, overflow: 'hidden' },
  screen: { flex: 1 },
  gone: { opacity: 0 },
  summary: { fontSize: theme.base.text.xxs, lineHeight: 16, fontVariant: ['tabular-nums'] },
  summaryLive: { fontWeight: theme.base.weight.medium },
  wfStatus: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full, overflow: 'hidden' },
  scroll: { flex: 1 },
  body: { padding: theme.base.space[4], gap: theme.base.space[5] },
  detail: { flex: 1, minHeight: 0 },
  detailPadded: { paddingHorizontal: theme.base.space[4] },
  olderToggle: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44, paddingHorizontal: theme.base.space[4], borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  olderLabel: { flex: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  retry: { minHeight: 44, minWidth: 44, justifyContent: 'center', alignSelf: 'flex-start' },
  center: { alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[4] },
  muted: { fontSize: theme.base.text.sm, textAlign: 'center' },
  empty: { fontSize: theme.base.text.sm, textAlign: 'center', paddingVertical: theme.base.space[4] },
  err: { fontSize: theme.base.text.xs, marginTop: theme.base.space[2] },
  shell: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3] },
  shellBody: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  shellCmd: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs },
  shellMeta: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxxs },
  stopping: { fontSize: theme.base.text.xxxs, paddingRight: theme.base.space[3] },
  taskRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  taskOpen: { flex: 1, minWidth: 0, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44 },
  grow: { flex: 1, minWidth: 0 },
  stop: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  stopGlyph: { width: 10, height: 10, borderRadius: theme.base.space[0.5] },
  taskName: { flex: 1, minWidth: 0, fontSize: theme.base.text.sm },
  taskTime: { fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  error: { fontSize: theme.base.text.sm, textAlign: 'center', padding: theme.base.space[4] },
}));
