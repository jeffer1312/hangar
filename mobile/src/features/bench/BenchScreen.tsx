import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Stack, useFocusEffect, useLocalSearchParams, useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import {
  benchCaseGroups, benchCompetitorCards, benchCompetitorIds, benchCompetitorName, benchElapsed, benchMinutes, benchPct, benchReady, benchRunActive, benchTasks,
  benchUsd, benchVerdictText, benchWhen, dropBenchCompetitor, errorText, getBenchCase, getBenchOverview, getBenchRun, getBenchSuiteCases,
  retryBenchCompetitor, stopBenchRun,
  type BenchCaseDetail, type BenchCaseInfo, type BenchCaseRow, type BenchCompetitor, type BenchExec, type BenchOverview, type BenchPaused, type BenchRunDetail,
  type BenchRunning, type BenchRunSummary, type BenchSuiteCases, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Pagina } from '../config/Pagina';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors } from '../config/colors';
import { keptGet, keptSet, serverScope, useKept, useKeptPage } from '../config/keptState';
import { Button } from '../config/WhatsAppParts';
import { MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { readSessionSummary } from '../sessions/keptSummary';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { Sheet } from '../../ui/Sheet';
import { haptic } from '../../ui/haptics';
import { useNow } from '../../ui/useNow';
import { useBenchFeed, useBenchFeedStale } from './benchFeed';
import { AgentHead, agentDetail, GroupTitle, LiveCard, RunRow, Track, type Load } from './BenchParts';

// O celular acompanha, para e decide sobre o agente pausado; começar comparação e escrever tarefa ficam no desktop.
type Params = { server?: string; view?: string; run?: string; suite?: string; case?: string };

const owned = (s: Server | null | undefined) => (s && !s.invite && !s.disabled && !s.removed && !s.ephemeral ? s : null);
// Servidor de antes da bancada não tem a rota do overview: o texto diz para atualizar, não "falhou". Nas outras leituras
// o 404 é da rodada ou do caso que não existe.
const overviewFailure = (e: unknown) => ((e as { status?: number } | null)?.status === 404 ? m.native_bench_old_server() : errorText(e));
const param = (v: string | string[] | undefined) => (Array.isArray(v) ? v[0] : v) || undefined;

type LoadOptions = { refresh?: string; failure?: (e: unknown) => string };

/** Lê ao focar a tela e quando `key` (o que se lê) ou `refresh` (só reler) mudam; a resposta de uma leitura que já não é
 * a última não entra. */
function useLoad<T>(read: (() => Promise<T>) | null, key: string, { refresh = '', failure = errorText }: LoadOptions = {}): [Load<T>, () => void] {
  const [state, setState] = useState<{ key: string; load: Load<T> }>({ key, load: { kind: 'loading' } });
  const seq = useRef(0);
  const latest = useRef({ read, key, failure });
  latest.current = { read, key, failure };
  const run = useCallback(() => {
    const id = ++seq.current;
    const { read: current, key: at, failure: fail } = latest.current;
    // Sem leitura, o que era de outra chave sai.
    if (!current) { setState({ key: at, load: { kind: 'loading' } }); return; }
    // Reler a mesma chave mantém o que já aparece (voltar à tela não pisca "carregando"); outra chave não herda o dado.
    setState((prev) => (prev.key === at && prev.load.kind === 'ok' ? prev : { key: at, load: { kind: 'loading' } }));
    // Releitura que falha mantém o que já aparece; a camada da API já leva a falha ao diário.
    current().then((data) => { if (id === seq.current) setState({ key: at, load: { kind: 'ok', data } }); },
      (e: unknown) => { if (id === seq.current) setState((prev) => (prev.key === at && prev.load.kind === 'ok' ? prev : { key: at, load: { kind: 'error', text: fail(e) } })); });
  }, []);
  // Ao focar e a cada `key` ou `refresh` novo: voltar à tela mostra o andamento na hora.
  useFocusEffect(useCallback(() => { run(); }, [key, refresh, run]));
  // Entre a troca da chave e a leitura nova, o dado da anterior não aparece.
  return [state.key === key ? state.load : { kind: 'loading' }, run];
}

export function BenchRoute() {
  const p = useLocalSearchParams<Params>();
  const id = param(p.server);
  const server = owned(useServers((s) => (id ? s.servers.find((x) => x.id === id) ?? null : s.active())));
  // O evento `bench` chega pela lista ao vivo: aberta pelo aviso, a página a mantém ligada.
  useEffect(() => useSessions.getState().retain(), []);
  const view = param(p.view);
  const title = view === 'result' ? m.bench_mobile_result() : view === 'review' ? m.bench_mobile_review_title()
    : view === 'case' ? param(p.case) ?? '' : m.native_settings_page_bench();
  let body: ReactNode;
  if (!server) body = <Notice text={m.lista_acesso_recusado()} error />;
  else if (view === 'result' && p.run) body = <BenchResult server={server} runId={param(p.run)!} />;
  else if (view === 'review' && p.suite) body = <BenchReview server={server} suite={param(p.suite)!} />;
  else if (view === 'case' && p.suite && p.case) body = <BenchCase server={server} suite={param(p.suite)!} id={param(p.case)!} />;
  else body = <BenchHome key={server.id} server={server} />;
  return <Pagina><Stack.Screen options={{ title }} />{body}</Pagina>;
}

/** `flush`: dentro de um cartão, que já tem o recuo dele. */
function Notice({ text, error = false, flush = false }: { text: string; error?: boolean; flush?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Text selectable accessibilityRole={error ? 'alert' : undefined} accessibilityLiveRegion="polite"
    style={[flush ? styles.small : styles.notice, { color: error ? theme.tokens.status.error : c.text }]}>{text}</Text>;
}

function Status<T>({ load, retry, children }: { load: Load<T>; retry: () => void; children: (data: T) => ReactNode }) {
  if (load.kind === 'loading') return <MachineHelp>{m.comum_carregando()}</MachineHelp>;
  if (load.kind === 'error') return <><Notice text={load.text} error /><MachineGroup><MachineRow title={m.orq_panel_retry()} action onPress={retry} /></MachineGroup></>;
  return <>{children(load.data)}</>;
}

type Action = 'stop' | 'retry' | 'drop';
interface ActionState { busy: Action | null; error: string | null }
const IDLE: ActionState = { busy: null, error: null };

// O código do servidor que a tela sabe dizer; o resto sai com o texto que ele mandou.
function actionFailure(e: unknown): string {
  const { code, envelope } = (e ?? {}) as { code?: string; envelope?: { msg?: unknown } };
  if (code === 'bench_run_not_active') return m.bench_mobile_stop_ended();
  if (code === 'bench_competitor_not_paused') return m.bench_mobile_paused_gone();
  return typeof envelope?.msg === 'string' && envelope.msg ? envelope.msg : errorText(e);
}

/** A ação em curso e o erro dela, guardados fora da tela; no fim relê, dê certo ou não. */
function useBenchAction(server: Server, field: string, reload: () => void): [ActionState, (name: Action, work: () => Promise<void>) => Promise<void>] {
  const key = useKeptPage('bench', serverScope(server))(field);
  const [state] = useKept<ActionState>(key, IDLE);
  const run = async (name: Action, work: () => Promise<void>) => {
    if (keptGet(key, IDLE).busy) return;
    keptSet<ActionState>(key, { busy: name, error: null });
    try {
      await work();
      keptSet(key, IDLE);
      haptic.success();
    } catch (e) {
      keptSet<ActionState>(key, { busy: null, error: actionFailure(e) });
      haptic.error();
    }
    reload();
  };
  return [state, run];
}

function StopSheet({ onConfirm, onClose }: { onConfirm: () => void; onClose: () => void }) {
  const insets = useSafeAreaInsets();
  const c = useSettingsColors();
  return <Sheet open onDismiss={onClose}>
    <ScrollView contentContainerStyle={[styles.sheet, { paddingBottom: insets.bottom + 24 }]}>
      <Text accessibilityRole="header" style={[styles.strong, { color: c.text }]}>{m.bench_mobile_stop_title()}</Text>
      <Text style={[styles.body, { color: c.muted }]}>{m.bench_mobile_stop_body()}</Text>
      <Button kind="danger" label={m.bench_mobile_stop()} onPress={onConfirm} />
      <Button kind="ghost" label={m.comum_cancelar()} onPress={onClose} />
    </ScrollView>
  </Sheet>;
}

function RunningCard({ server, run, execs, reload }: { server: Server; run: BenchRunSummary; execs?: BenchExec[]; reload: () => void }) {
  const [asking, setAsking] = useState(false);
  const [state, act] = useBenchAction(server, `stop:${run.run_id}`, reload);
  const stopping = run.state === 'stopping' || state.busy === 'stop';
  return <>
    <LiveCard run={run} execs={execs} footer={<>
      {state.error ? <Notice text={state.error} error flush /> : null}
      <Button kind="danger" label={stopping ? m.bench_mobile_stopping() : m.bench_mobile_stop()} loading={stopping} onPress={() => setAsking(true)} />
    </>} />
    {asking && !stopping ? <StopSheet onClose={() => setAsking(false)}
      onConfirm={() => { setAsking(false); void act('stop', () => stopBenchRun(server, run.run_id)); }} /> : null}
  </>;
}

function PausedCard({ server, run, paused, reload }: { server: Server; run: BenchRunSummary; paused: BenchPaused; reload: () => void }) {
  const c = useSettingsColors();
  const [state, act] = useBenchAction(server, `paused:${run.run_id}:${paused.competitor}:${paused.since_ts ?? ''}`, reload);
  // Sozinho não há com quem seguir.
  const others = run.competitors.length - run.dropped.length > 1;
  return <SectionCard icon="TriangleAlert" tone="danger" title={m.bench_mobile_paused_title({ nome: benchCompetitorName(run, paused.competitor) })}
    subtitle={paused.reason || undefined}>
    <View style={styles.card}>
      <Text style={[styles.small, { color: c.muted }]}>{m.bench_mobile_paused_note()}</Text>
      {state.error ? <Notice text={state.error} error flush /> : null}
      {run.capped ? <Text style={[styles.small, { color: c.muted }]}>{m.bench_mobile_continue_desktop()}</Text>
        : <Button label={m.bench_mobile_retry()} loading={state.busy === 'retry'} disabled={state.busy === 'drop'}
          onPress={() => void act('retry', () => retryBenchCompetitor(server, run.run_id, paused.competitor))} />}
      {others ? <Button kind="ghost" label={m.bench_mobile_drop()} loading={state.busy === 'drop'} disabled={state.busy === 'retry'}
        onPress={() => void act('drop', () => dropBenchCompetitor(server, run.run_id, paused.competitor))} /> : null}
    </View>
  </SectionCard>;
}

function AgentTask({ server, agent, task, title }: { server: Server; agent: BenchCompetitor; task: BenchRunning; title: string }) {
  const c = useSettingsColors();
  const router = useRouter();
  const now = useNow(true, 30000);
  const row = useSessions((s) => (task.session ? s.byServerRecord?.[server.id]?.find((x) => x.name === task.session) : undefined));
  const last = row ? readSessionSummary(row, { current_tool: true }) : null;
  const since = task.since_ts === null ? '' : m.bench_mobile_since({ tempo: benchElapsed(now / 1000 - task.since_ts) });
  return <>
    <View style={styles.task}>
      <Text style={[styles.body, { color: c.text }]}>{title || task.case}</Text>
      <Text style={[styles.small, { color: c.muted }]}>{[title ? task.case : '', since].filter(Boolean).join(' · ')}</Text>
      {last ? <View style={[styles.message, { backgroundColor: c.inset }]}>
        <Text style={[styles.small, { color: c.faint }]}>{last.kind === 'working' ? m.bench_mobile_doing_now() : m.bench_mobile_last_message()}</Text>
        <Text style={[styles.body, { color: c.text }]} numberOfLines={4}>{last.text}</Text>
      </View> : null}
    </View>
    {/* Servidor sem `bench_env` abriria a conversa com o envio ligado. */}
    {task.session && row?.bench_env ? <MachineRow title={m.bench_mobile_open_chat()} accessibilityLabel={`${m.bench_mobile_open_chat()}: ${agent.name || agent.id}, ${title || task.case}`} action
      onPress={() => router.push(`/s/${encodeURIComponent(server.id)}/${encodeURIComponent(task.session!)}` as never)} /> : null}
  </>;
}

/** O que cada agente faz agora. */
function AgentCard({ server, run, agent, titles }: { server: Server; run: BenchRunSummary; agent: BenchCompetitor; titles: Map<string, string> }) {
  const tasks = run.running.filter((r) => r.competitor === agent.id);
  const state = run.dropped.includes(agent.id) ? m.bench_mobile_agent_dropped()
    : run.paused.some((p) => p.competitor === agent.id) ? m.bench_mobile_agent_paused()
    : tasks.length ? '' : m.bench_mobile_agent_idle();
  return <SectionCard>
    <View style={styles.card}><AgentHead agent={agent} detail={agentDetail(agent, state)} /></View>
    {tasks.map((task) => <AgentTask key={task.exec_id} server={server} agent={agent} task={task} title={titles.get(task.case) ?? ''} />)}
  </SectionCard>;
}

export function BenchHome({ server }: { server: Server }) {
  const router = useRouter();
  const feed = useBenchFeed(server.id);
  // A queda do stream relê: o andamento volta a vir da leitura, não do último evento.
  const stale = useBenchFeedStale(server.id);
  // O fim de uma comparação muda a lista e as tarefas para revisar: relê tudo.
  const finishedKey = feed?.finished ? `${feed.finished.run_id}:${feed.finished.state}` : '';
  const key = `${server.id}|${server.baseUrl}`;
  const refresh = `${finishedKey}|${feed && !feed.active ? 'idle' : 'busy'}|${stale ? 'stale' : 'live'}`;
  const [overview, reload] = useLoad<BenchOverview>(() => getBenchOverview(server), key, { refresh, failure: overviewFailure });
  const data = overview.kind === 'ok' ? overview.data : null;
  // O evento é mais novo que a leitura: quando chegou, é ele quem diz a rodada ativa.
  const active = feed ? feed.active : data?.active ?? null;
  // A interrompida vem à parte no overview e pode se repetir na lista.
  const past = [data?.interrupted, ...(data?.runs ?? [])].filter((r, i, all): r is BenchRunSummary =>
    !!r && !benchRunActive(r.state) && r.run_id !== active?.run_id && all.findIndex((x) => x?.run_id === r.run_id) === i);
  const waiting = active ?? data?.interrupted ?? null;
  const suitePath = (active ?? past[0] ?? data?.runs[0])?.suite_path ?? '';
  // O resumo traz só o código da tarefa; o título vem do detalhe, e sem ele fica o código.
  // Relido a cada tarefa pronta ou agente que sai: o tempo que falta sai das que terminaram e das que restam.
  const [detail] = useLoad<BenchRunDetail>(active ? () => getBenchRun(server, active.run_id) : null, `${key}|${active?.run_id ?? ''}`, { refresh: active ? `${active.done}/${active.total}` : '' });
  const titles = useMemo(() => new Map((detail.kind === 'ok' ? detail.data.cases : []).map((x) => [x.case, x.title])), [detail]);
  const [cases] = useLoad<BenchSuiteCases>(suitePath ? () => getBenchSuiteCases(server, suitePath) : null, `${key}|${suitePath}`, { refresh });
  const suite = data?.suites.find((s) => s.path === suitePath);
  const open = (params: Record<string, string>) => router.push({ pathname: '/config/bench', params: { server: server.id, ...params } } as never);
  return <Status load={overview} retry={reload}>{() => {
    if (!active && !past.length) return <>
      <SectionCard icon="FlaskConical" title={m.bench_mobile_empty_title()}><View style={styles.pad}><MachineHelp>{m.bench_mobile_empty_body()}</MachineHelp></View></SectionCard>
      <MachineHelp>{m.bench_mobile_desktop_only()}</MachineHelp>
    </>;
    return <>
      {active ? <><GroupTitle>{m.bench_mobile_now()}</GroupTitle><RunningCard key={active.run_id} server={server} run={active}
        execs={detail.kind === 'ok' ? detail.data.execs : undefined} reload={reload} /></> : null}
      {waiting?.paused.map((p) => <PausedCard key={`${waiting.run_id}:${p.competitor}`} server={server} run={waiting} paused={p} reload={reload} />)}
      {active && active.competitors.length ? <>
        <GroupTitle>{m.bench_mobile_doing()}</GroupTitle>
        {active.competitors.map((agent) => <AgentCard key={agent.id} server={server} run={active} agent={agent} titles={titles} />)}
      </> : null}
      <GroupTitle>{m.bench_mobile_runs()}</GroupTitle>
      {past.length ? <MachineGroup>{past.map((run) => <RunRow key={run.run_id} run={run} resolvable={run.run_id === waiting?.run_id} onPress={() => open({ view: 'result', run: run.run_id })} />)}</MachineGroup>
        : <MachineHelp>{m.bench_mobile_no_last()}</MachineHelp>}
      {suitePath ? <>
        <GroupTitle>{suite?.name || m.bench_mobile_suite()}</GroupTitle>
        <MachineGroup>
          <MachineRow title={m.bench_mobile_review_title()} description={cases.kind === 'error' ? cases.text : m.bench_mobile_review_sub()}
            value={cases.kind === 'ok' ? String(cases.data.review.length) : undefined} valueTone={cases.kind === 'ok' && cases.data.review.length ? 'accent' : undefined}
            onPress={() => open({ view: 'review', suite: suitePath })} />
          {suite ? <MachineRow title={m.bench_mobile_suite()}
            description={m.bench_mobile_suite_counts({ tarefas: benchTasks(suite.cases), front: String(suite.front), back: String(suite.back) })} /> : null}
        </MachineGroup>
      </> : null}
      <MachineHelp>{m.bench_mobile_desktop_only()}</MachineHelp>
    </>;
  }}</Status>;
}

const cellText = (e: BenchExec | null) => (!e ? '—' : e.state === 'done' && e.pct !== null ? benchPct(e.pct) : e.state === 'failed' ? m.bench_mobile_no_grade() : '—');
const CATEGORY: Record<string, () => string> = { front: m.bench_mobile_front, back: m.bench_mobile_back };
const caseCode = (info: BenchCaseInfo) => [info.title ? info.case : '', info.category ? CATEGORY[info.category]?.() ?? info.category : ''].filter(Boolean).join(' · ');

export function BenchResult({ server, runId }: { server: Server; runId: string }) {
  const [load, reload] = useLoad<BenchRunDetail>(() => getBenchRun(server, runId), `${server.id}|${runId}`);
  return <Status load={load} retry={reload}>{(d) => <ResultBody detail={d} />}</Status>;
}

/** Uma tarefa: o título, o código pequeno embaixo e a nota de cada agente. `compare`: pinta a melhor e a pior. */
function TaskRow({ row, agents, compare = false }: { row: BenchCaseRow; agents: BenchCompetitor[]; compare?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const code = caseCode(row.info);
  const grades = row.cells.flatMap((e) => (e?.state === 'done' && e.pct !== null ? [e.pct] : []));
  const [low, high] = [Math.min(...grades), Math.max(...grades)];
  const tone = (e: BenchExec | null) => (e?.state === 'failed' ? theme.tokens.status.warning
    : !compare || low === high || e?.pct == null ? c.text
    : e.pct === high ? theme.tokens.status.success : e.pct === low ? theme.tokens.status.error : c.text);
  return <MachineRow title={row.info.title || row.info.case} description={row.suspect ? m.bench_mobile_suspect() : undefined} meta={<>
    {code ? <Text style={[styles.small, { color: c.faint }]}>{code}</Text> : null}
    {agents.map((agent, i) => <View key={agent.id} style={styles.score}>
      {agent.harness ? <ProviderGlyph provider={agent.harness} size={18} /> : null}
      <Text style={[styles.small, styles.scoreName, { color: c.muted }]}>{agent.name || agent.id}</Text>
      <Text style={[styles.scoreValue, { color: tone(row.cells[i]) }]}>{cellText(row.cells[i])}</Text>
    </View>)}
  </>} />;
}

function Figure({ label, value }: { label: string; value: string }) {
  const c = useSettingsColors();
  return <View style={styles.figure}>
    <Text style={[styles.small, { color: c.muted }]}>{label}</Text>
    <Text style={[styles.scoreValue, { color: c.text }]}>{value}</Text>
  </View>;
}

function Collapsed({ title, rows, agents }: { title: string; rows: BenchCaseRow[]; agents: BenchCompetitor[] }) {
  const [open, setOpen] = useState(false);
  if (!rows.length) return null;
  return <MachineGroup>
    <MachineRow title={title} expanded={open} onPress={() => setOpen((v) => !v)} />
    {open ? rows.map((r) => <TaskRow key={r.info.case} row={r} agents={agents} />) : null}
  </MachineGroup>;
}

function ResultBody({ detail }: { detail: BenchRunDetail }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const run = detail.summary;
  const name = useCallback((id: string) => benchCompetitorName(detail.summary, id), [detail]);
  const ids = useMemo(() => benchCompetitorIds(detail), [detail]);
  const agents = useMemo(() => ids.map((id): BenchCompetitor => detail.summary.competitors.find((x) => x.id === id)
    ?? { id, name: id, harness: null, effort: null, mean_pct: null }), [detail, ids]);
  const groups = useMemo(() => benchCaseGroups(detail, ids), [detail, ids]);
  const cards = useMemo(() => benchCompetitorCards(detail), [detail]);
  const alone = ids.length === 1;
  const partial = run.state === 'stopped' ? m.bench_mobile_stopped() : run.state === 'interrupted' ? m.bench_mobile_interrupted() : null;
  const text = !alone && detail.verdict.all ? benchVerdictText(detail.verdict.all, name, ids.length) : null;
  return <>
    <View style={styles.verdict}>
      <Text style={[styles.small, { color: c.muted }]}>{[run.suite_name, benchTasks(run.cases), benchWhen(run.created_ts)].filter(Boolean).join(' · ')}</Text>
      {partial ? <Text style={[styles.small, { color: theme.tokens.status.warning }]}>{`${partial} · ${benchReady(run.done, run.total)}`}</Text> : null}
      {text ? <Text accessibilityRole="header" style={[styles.headline, { color: c.text }]}>{text.head}</Text>
        : alone ? <Text style={[styles.strong, { color: c.text }]}>{`${name(ids[0])} ${m.bench_mobile_alone()}`}</Text> : null}
      {text?.why.map((line, ix) => <Text key={ix} style={[styles.body, { color: c.muted }]}>{line}</Text>)}
    </View>
    {cards.map((card, i) => <SectionCard key={card.id}><View style={styles.card}>
      <AgentHead agent={agents[i]} detail={agentDetail(agents[i], run.dropped.includes(card.id) ? m.bench_mobile_agent_dropped() : '')} />
      <Text style={[styles.big, { color: c.text }]}>{card.mean === null ? m.bench_mobile_no_grade() : benchPct(card.mean)}</Text>
      {card.mean === null ? null : <>
        <Text style={[styles.small, { color: c.muted }]}>{m.bench_mobile_passed({ tarefas: benchTasks(card.graded) })}</Text>
        <Track value={card.mean / 100} color={theme.tokens.status.success} />
      </>}
      {card.cost === null ? null : <Figure label={m.bench_mobile_cost()} value={benchUsd(card.cost)} />}
      {card.time === null ? null : <Figure label={m.bench_mobile_time()} value={benchMinutes(card.time)} />}
    </View></SectionCard>)}
    {detail.holdout && detail.holdout.cases > 0 ? <>
      <GroupTitle>{m.bench_mobile_final({ tarefas: benchTasks(detail.holdout.cases) })}</GroupTitle>
      <MachineGroup>{detail.holdout.competitors.map((row) => <MachineRow key={row.id} title={row.name || name(row.id)}
        description={m.bench_mobile_graded({ n: String(row.graded), total: String(row.executions) })}
        value={row.mean_pct === null ? m.bench_mobile_no_grade() : benchPct(row.mean_pct)} />)}</MachineGroup>
    </> : null}
    {/* Sozinho não há com o que comparar: a lista é só das tarefas dele. */}
    {alone ? <>
      <GroupTitle>{m.bench_mobile_tasks()}</GroupTitle>
      <MachineGroup>{groups.none.map((r) => <TaskRow key={r.info.case} row={r} agents={agents} />)}</MachineGroup>
    </> : <>
      <GroupTitle>{m.bench_mobile_differ()}</GroupTitle>
      {groups.differ.length ? <MachineGroup>{groups.differ.map((r) => <TaskRow key={r.info.case} row={r} agents={agents} compare />)}</MachineGroup>
        : <MachineHelp>{m.bench_mobile_differ_none()}</MachineHelp>}
      <Collapsed title={m.bench_mobile_same({ tarefas: benchTasks(groups.same.length) })} rows={groups.same} agents={agents} />
      <Collapsed title={m.bench_mobile_none({ tarefas: benchTasks(groups.none.length) })} rows={groups.none} agents={agents} />
    </>}
  </>;
}

const who = (names: string[]) => (names.length === 2 ? m.bench_mobile_and({ a: names[0], b: names[1] }) : names.join(', '));

export function BenchReview({ server, suite }: { server: Server; suite: string }) {
  const router = useRouter();
  const [load, reload] = useLoad<BenchSuiteCases>(() => getBenchSuiteCases(server, suite), `${server.id}|${suite}`);
  return <Status load={load} retry={reload}>{(d) => <>
    <MachineHelp>{m.bench_mobile_review_why()}</MachineHelp>
    {d.review.length ? <MachineGroup>{d.review.map((r) => <MachineRow key={`${r.case}:${r.test}`} title={r.title || r.case}
      description={[r.title ? r.case : '', r.failed_by.length ? `${(r.failed_by.length === 1 ? m.bench_mobile_missed_one : m.bench_mobile_missed)({ quem: who(r.failed_by) })} ${r.test}` : r.test].filter(Boolean).join('\n')}
      onPress={() => router.push({ pathname: '/config/bench', params: { server: server.id, view: 'case', suite, case: r.case } } as never)} />)}</MachineGroup>
      : <MachineHelp>{d.run_id ? m.bench_mobile_review_none() : m.bench_mobile_review_no_run()}</MachineHelp>}
  </>}</Status>;
}

export function BenchCase({ server, suite, id }: { server: Server; suite: string; id: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const md = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const [load, reload] = useLoad<BenchCaseDetail>(() => getBenchCase(server, suite, id), `${server.id}|${suite}|${id}`);
  return <Status load={load} retry={reload}>{(d) => <>
    <GroupTitle>{m.bench_mobile_prompt()}</GroupTitle>
    <SectionCard><View style={styles.pad}><EnrichedMarkdownText markdown={d.prompt} markdownStyle={md} flavor="github" /></View></SectionCard>
    {d.interface ? <>
      <GroupTitle>{m.bench_mobile_interface()}</GroupTitle>
      <SectionCard><View style={styles.pad}><EnrichedMarkdownText markdown={d.interface} markdownStyle={md} flavor="github" /></View></SectionCard>
    </> : null}
    {d.hidden.map((file) => <View key={file.path} style={styles.file}>
      <GroupTitle>{m.bench_mobile_hidden_file({ arquivo: file.path })}</GroupTitle>
      <SectionCard><View style={styles.pad}><Text selectable style={[styles.mono, { color: c.text }]}>{file.truncated ? `${file.text}\n…` : file.text}</Text></View></SectionCard>
    </View>)}
  </>}</Status>;
}

const styles = StyleSheet.create((theme) => ({
  pad: { padding: theme.base.space[4] },
  notice: { paddingHorizontal: theme.base.space[4], fontSize: theme.base.text.sm },
  strong: { flexShrink: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  sheet: { paddingHorizontal: theme.base.space[4], gap: theme.base.space[3] },
  card: { padding: theme.base.space[4], gap: theme.base.space[2] },
  task: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[3], gap: theme.base.space[1] },
  message: { marginTop: theme.base.space[1], padding: theme.base.space[3], borderRadius: theme.base.radius.md, gap: theme.base.space[1] },
  headline: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold },
  big: { fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold },
  figure: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  score: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  scoreName: { flex: 1, minWidth: 0 },
  scoreValue: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  verdict: { paddingHorizontal: theme.base.space[4], gap: theme.base.space[2] },
  file: { gap: theme.base.space[4] },
  mono: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs },
}));
