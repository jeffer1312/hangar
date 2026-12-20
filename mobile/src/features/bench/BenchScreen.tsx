import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Stack, useFocusEffect, useLocalSearchParams, useRouter } from 'expo-router';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import {
  benchCaseRows, benchCompetitorCards, benchCompetitorIds, benchCompetitorName, benchLiveText, benchMinutes, benchPct, benchRunActive,
  benchUsd, benchVerdictLine, benchVerdictText, errorText, getBenchCase, getBenchOverview, getBenchRun, getBenchSuiteCases,
  type BenchCaseDetail, type BenchExec, type BenchOverview, type BenchRunDetail, type BenchRunSummary, type BenchSuiteCases, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Pagina } from '../config/Pagina';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { useNow } from '../../ui/useNow';
import { useBenchFeed } from './benchFeed';

// O celular só acompanha a bancada: começar rodada e escrever caso ficam no desktop.
type Load<T> = { kind: 'loading' } | { kind: 'error'; text: string } | { kind: 'ok'; data: T };
type Params = { server?: string; view?: string; run?: string; suite?: string; case?: string };

const owned = (s: Server | null | undefined) => (s && !s.invite && !s.disabled && !s.removed && !s.ephemeral ? s : null);
// Servidor de antes da bancada não tem a rota: o texto diz para atualizar, não "falhou".
const failure = (e: unknown) => ((e as { status?: number } | null)?.status === 404 ? m.native_bench_old_server() : errorText(e));
const param = (v: string | string[] | undefined) => (Array.isArray(v) ? v[0] : v) || undefined;

/** Lê ao focar a tela e quando `key` muda; a resposta de uma leitura que já não é a última não entra. */
function useLoad<T>(read: (() => Promise<T>) | null, key: string): [Load<T>, () => void] {
  const [state, setState] = useState<Load<T>>({ kind: 'loading' });
  const seq = useRef(0);
  const readRef = useRef(read);
  readRef.current = read;
  const run = useCallback(() => {
    const id = ++seq.current;
    const current = readRef.current;
    if (!current) return;
    // A releitura mantém o que já aparece: voltar à tela não pisca "carregando".
    setState((prev) => (prev.kind === 'ok' ? prev : { kind: 'loading' }));
    current().then((data) => { if (id === seq.current) setState({ kind: 'ok', data }); },
      (e: unknown) => { if (id === seq.current) setState({ kind: 'error', text: failure(e) }); });
  }, []);
  // Ao focar e a cada `key` nova: voltar à tela mostra o andamento na hora.
  useFocusEffect(useCallback(() => { run(); }, [key, run]));
  return [state, run];
}

export function BenchRoute() {
  const p = useLocalSearchParams<Params>();
  const id = param(p.server);
  const server = owned(useServers((s) => (id ? s.servers.find((x) => x.id === id) ?? null : s.active())));
  // O evento `bench` chega pela lista ao vivo: aberta pelo aviso, a página a mantém ligada.
  useEffect(() => useSessions.getState().retain(), []);
  const view = param(p.view);
  const title = view === 'result' ? m.native_bench_tab_result() : view === 'review' ? m.native_bench_cases_review_title()
    : view === 'case' ? param(p.case) ?? '' : m.native_settings_page_bench();
  let body: ReactNode;
  if (!server) body = <Notice text={m.lista_acesso_recusado()} error />;
  else if (view === 'result' && p.run) body = <BenchResult server={server} runId={param(p.run)!} />;
  else if (view === 'review' && p.suite) body = <BenchReview server={server} suite={param(p.suite)!} />;
  else if (view === 'case' && p.suite && p.case) body = <BenchCase server={server} suite={param(p.suite)!} id={param(p.case)!} />;
  else body = <BenchHome key={server.id} server={server} />;
  return <Pagina><Stack.Screen options={{ title }} />{body}</Pagina>;
}

function Notice({ text, error = false }: { text: string; error?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Text selectable accessibilityRole={error ? 'alert' : undefined} accessibilityLiveRegion="polite"
    style={[styles.notice, { color: error ? theme.tokens.status.error : c.text }]}>{text}</Text>;
}

function GroupTitle({ children }: { children: string }) {
  const c = useSettingsColors();
  return <Text accessibilityRole="header" style={[styles.groupTitle, { color: c.muted }]}>{children}</Text>;
}

function Status<T>({ load, retry, children }: { load: Load<T>; retry: () => void; children: (data: T) => ReactNode }) {
  if (load.kind === 'loading') return <MachineHelp>{m.comum_carregando()}</MachineHelp>;
  if (load.kind === 'error') return <><Notice text={load.text} error /><MachineGroup><MachineRow title={m.orq_panel_retry()} action onPress={retry} /></MachineGroup></>;
  return <>{children(load.data)}</>;
}

export function BenchHome({ server }: { server: Server }) {
  const router = useRouter();
  const feed = useBenchFeed(server.id);
  // O fim de uma rodada troca a última rodada e os casos para revisar: relê tudo.
  const finishedKey = feed?.finished ? `${feed.finished.run_id}:${feed.finished.state}` : '';
  const key = `${server.id}|${server.baseUrl}|${finishedKey}|${feed && !feed.active ? 'idle' : 'busy'}`;
  const [overview, reload] = useLoad<BenchOverview>(() => getBenchOverview(server), key);
  const data = overview.kind === 'ok' ? overview.data : null;
  // O evento é mais novo que a leitura: quando chegou, é ele quem diz a rodada ativa.
  const active = feed ? feed.active : data?.active ?? null;
  const last = data?.runs.find((r) => !benchRunActive(r.state) && r.run_id !== active?.run_id) ?? null;
  const suitePath = (active ?? last ?? data?.runs[0])?.suite_path ?? '';
  const [detail] = useLoad<BenchRunDetail>(last ? () => getBenchRun(server, last.run_id) : null, `${key}|${last?.run_id ?? ''}`);
  const [cases] = useLoad<BenchSuiteCases>(suitePath ? () => getBenchSuiteCases(server, suitePath) : null, `${key}|${suitePath}`);
  const suite = data?.suites.find((s) => s.path === suitePath);
  const open = (params: Record<string, string>) => router.push({ pathname: '/config/bench', params: { server: server.id, ...params } } as never);
  return <Status load={overview} retry={reload}>{(o) => {
    if (!active && !o.runs.length) return <>
      <SectionCard icon="FlaskConical" title={m.native_bench_empty_title()}><View style={styles.pad}><MachineHelp>{m.native_bench_empty_body()}</MachineHelp></View></SectionCard>
      <MachineHelp>{m.bench_mobile_desktop_only()}</MachineHelp>
    </>;
    return <>
      {active ? <><GroupTitle>{m.native_bench_run_now()}</GroupTitle><LiveCard run={active} /></> : null}
      <GroupTitle>{m.bench_mobile_last_run()}</GroupTitle>
      {last ? <MachineGroup><LastRunRow run={last} detail={detail} onPress={() => open({ view: 'result', run: last.run_id })} /></MachineGroup>
        : <MachineHelp>{m.bench_mobile_no_last()}</MachineHelp>}
      {suitePath ? <>
        <GroupTitle>{suite?.name || m.native_bench_new_suite()}</GroupTitle>
        <MachineGroup>
          <MachineRow title={m.native_bench_cases_review_title()} description={cases.kind === 'error' ? cases.text : m.bench_mobile_review_sub()}
            value={cases.kind === 'ok' ? String(cases.data.review.length) : undefined} valueTone={cases.kind === 'ok' && cases.data.review.length ? 'accent' : undefined}
            onPress={() => open({ view: 'review', suite: suitePath })} />
          {suite ? <MachineRow title={m.native_bench_tab_cases()} description={m.native_bench_new_suite_counts({ n: String(suite.cases), front: String(suite.front), back: String(suite.back) })} /> : null}
        </MachineGroup>
      </> : null}
      <MachineHelp>{m.bench_mobile_desktop_only()}</MachineHelp>
    </>;
  }}</Status>;
}

function LastRunRow({ run, detail, onPress }: { run: BenchRunSummary; detail: Load<BenchRunDetail>; onPress: () => void }) {
  const verdict = detail.kind === 'ok' ? detail.data.verdict.all : null;
  const line = verdict ? benchVerdictLine(verdict, (id) => benchCompetitorName(detail.kind === 'ok' ? detail.data.summary : run, id)) : null;
  const description = detail.kind === 'error' ? detail.text : detail.kind === 'loading' ? m.comum_carregando() : line?.detail ?? run.suite_name;
  return <MachineRow title={line?.title ?? run.suite_name} description={description || undefined} onPress={onPress} />;
}

export function LiveCard({ run }: { run: BenchRunSummary }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const running = run.state === 'running';
  // O tempo andando entre um evento e outro; parado, fica o último.
  const now = useNow(running, 30000);
  const live = benchLiveText(run, now / 1000);
  const tone = running ? c.accentText : theme.tokens.status.warning;
  const pill = run.state === 'stopping' ? m.native_bench_live_stopping() : run.state === 'interrupted' ? m.native_bench_live_interrupted() : m.native_bench_live_running();
  const names = run.competitors.map((x) => x.name || x.id).join(' × ');
  return <SectionCard>
    <View style={styles.live}>
      <View style={styles.liveHead}>
        <Text style={[styles.strong, { color: c.text }]} numberOfLines={2}>{run.suite_name}</Text>
        <Text style={[styles.pill, { color: tone, borderColor: withAlpha(tone, 0.5) }]}>{pill}</Text>
      </View>
      {names ? <Text style={[styles.small, { color: c.muted }]}>{names}</Text> : null}
      <View accessible accessibilityRole="progressbar" accessibilityLabel={m.native_bench_pill_aria({ feitas: String(live.finished), total: String(live.total) })}
        accessibilityValue={{ min: 0, max: live.total, now: live.finished }} style={[styles.track, { backgroundColor: c.border }]}>
        <View style={[styles.fill, { width: `${Math.round(live.progress * 100)}%` as const, backgroundColor: tone }]} />
      </View>
      <View style={styles.liveFoot}>
        <Text style={[styles.small, { color: c.text }]}>{live.line}</Text>
        <Text style={[styles.small, { color: c.text }]}>{live.spent}</Text>
      </View>
      {live.failed ? <Text style={[styles.small, { color: theme.tokens.status.warning }]}>{live.failed}</Text> : null}
      {run.error ? <Text selectable style={[styles.small, { color: theme.tokens.status.error }]}>{run.error}</Text> : null}
      <Text style={[styles.small, { color: c.faint }]}>{run.state === 'interrupted' ? m.native_bench_live_interrupted_note() : m.native_bench_live_note()}</Text>
    </View>
  </SectionCard>;
}

const cellText = (e: BenchExec | null) => (!e ? '—' : e.state === 'done' && e.pct !== null ? benchPct(e.pct) : e.state === 'failed' ? m.native_bench_cell_no_grade() : '—');

export function BenchResult({ server, runId }: { server: Server; runId: string }) {
  const [load, reload] = useLoad<BenchRunDetail>(() => getBenchRun(server, runId), `${server.id}|${runId}`);
  return <Status load={load} retry={reload}>{(d) => <ResultBody detail={d} />}</Status>;
}

function ResultBody({ detail }: { detail: BenchRunDetail }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [showSame, setShowSame] = useState(false);
  const name = useCallback((id: string) => benchCompetitorName(detail.summary, id), [detail]);
  const ids = useMemo(() => benchCompetitorIds(detail), [detail]);
  const rows = useMemo(() => benchCaseRows(detail, ids), [detail, ids]);
  const cards = useMemo(() => benchCompetitorCards(detail), [detail]);
  const text = detail.verdict.all ? benchVerdictText(detail.verdict.all, name) : null;
  const differ = rows.filter((r) => r.differs);
  const same = rows.filter((r) => !r.differs);
  const tone = text?.win ? theme.tokens.status.success : text && text.chips.length ? theme.tokens.status.warning : c.muted;
  const caseRow = (r: (typeof rows)[number]) => <MachineRow key={r.info.case} title={r.info.category ? `${r.info.case} · ${r.info.category}` : r.info.case}
    description={[r.info.title, r.suspect ? m.native_bench_suspect_case() : ''].filter(Boolean).join('\n') || undefined}
    value={r.cells.map(cellText).join('\n')} />;
  return <>
    {text ? <SectionCard><View style={styles.verdict}>
      <Text style={[styles.pill, styles.pillStart, { color: tone, borderColor: withAlpha(tone, 0.5) }]}>{text.pill}</Text>
      <Text style={[styles.strong, { color: c.text }]}>{text.head}</Text>
      <Text style={[styles.body, { color: c.text }]}>{text.body}</Text>
      {text.chips.map((chip) => <Text key={chip.text} style={[styles.small, { color: chip.warn ? theme.tokens.status.warning : c.muted }]}>{chip.text}</Text>)}
      <Text style={[styles.small, { color: c.muted }]}>{text.trust}</Text>
    </View></SectionCard> : null}
    <MachineGroup>{cards.map((card) => {
      const cost = card.cost === null ? null : benchUsd(card.cost);
      const time = card.time === null ? null : benchMinutes(card.time);
      const perCase = cost && time ? m.bench_mobile_cost_time({ custo: cost, tempo: time }) : cost || time ? m.bench_mobile_per_case({ valor: (cost || time)! }) : '';
      const graded = card.graded < card.execs ? m.native_bench_holdout_graded({ n: String(card.graded), total: String(card.execs) }) : '';
      return <MachineRow key={card.id} title={name(card.id)} description={[perCase, graded].filter(Boolean).join(' · ') || undefined}
        value={card.mean === null ? m.native_bench_cell_no_grade() : benchPct(card.mean)} />;
    })}</MachineGroup>
    {detail.holdout && detail.holdout.cases > 0 ? <>
      <GroupTitle>{m.native_bench_holdout_title({ n: String(detail.holdout.cases) })}</GroupTitle>
      <MachineGroup>{detail.holdout.competitors.map((row) => <MachineRow key={row.id} title={row.name || name(row.id)}
        description={m.native_bench_holdout_graded({ n: String(row.graded), total: String(row.executions) })}
        value={row.mean_pct === null ? m.native_bench_cell_no_grade() : benchPct(row.mean_pct)} />)}</MachineGroup>
    </> : null}
    <GroupTitle>{m.bench_mobile_differ()}</GroupTitle>
    {differ.length ? <MachineGroup>{differ.map(caseRow)}</MachineGroup> : <MachineHelp>{m.bench_mobile_differ_none()}</MachineHelp>}
    {same.length ? <MachineGroup>
      <MachineRow title={same.length === 1 ? m.bench_mobile_same_one() : m.bench_mobile_same_many({ n: String(same.length) })}
        expanded={showSame} onPress={() => setShowSame((v) => !v)} />
      {showSame ? same.map(caseRow) : null}
    </MachineGroup> : null}
  </>;
}

const who = (names: string[]) => (names.length === 2 ? m.native_bench_cases_and({ a: names[0], b: names[1] }) : names.join(', '));

export function BenchReview({ server, suite }: { server: Server; suite: string }) {
  const router = useRouter();
  const [load, reload] = useLoad<BenchSuiteCases>(() => getBenchSuiteCases(server, suite), `${server.id}|${suite}`);
  return <Status load={load} retry={reload}>{(d) => <>
    <MachineHelp>{m.native_bench_cases_review_why()}</MachineHelp>
    {d.review.length ? <MachineGroup>{d.review.map((r) => <MachineRow key={`${r.case}:${r.test}`} title={r.title ? `${r.case} · ${r.title}` : r.case}
      description={r.failed_by.length ? `${m.native_bench_cases_missed({ quem: who(r.failed_by) })} ${r.test}` : r.test}
      onPress={() => router.push({ pathname: '/config/bench', params: { server: server.id, view: 'case', suite, case: r.case } } as never)} />)}</MachineGroup>
      : <MachineHelp>{d.run_id ? m.native_bench_cases_review_none() : m.native_bench_cases_review_no_run()}</MachineHelp>}
  </>}</Status>;
}

export function BenchCase({ server, suite, id }: { server: Server; suite: string; id: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const md = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const [load, reload] = useLoad<BenchCaseDetail>(() => getBenchCase(server, suite, id), `${server.id}|${suite}|${id}`);
  return <Status load={load} retry={reload}>{(d) => <>
    <GroupTitle>{m.native_bench_cases_prompt()}</GroupTitle>
    <SectionCard><View style={styles.pad}><EnrichedMarkdownText markdown={d.prompt} markdownStyle={md} flavor="github" /></View></SectionCard>
    {d.interface ? <>
      <GroupTitle>{m.native_bench_cases_interface()}</GroupTitle>
      <SectionCard><View style={styles.pad}><EnrichedMarkdownText markdown={d.interface} markdownStyle={md} flavor="github" /></View></SectionCard>
    </> : null}
    {d.hidden.map((file) => <View key={file.path} style={styles.file}>
      <GroupTitle>{m.native_bench_cases_hidden_file({ arquivo: file.path })}</GroupTitle>
      <SectionCard><View style={styles.pad}><Text selectable style={[styles.mono, { color: c.text }]}>{file.text}</Text></View></SectionCard>
    </View>)}
  </>}</Status>;
}

const styles = StyleSheet.create((theme) => ({
  groupTitle: { paddingHorizontal: theme.base.space[4], fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, marginBottom: -theme.base.space[2] },
  pad: { padding: theme.base.space[4] },
  notice: { paddingHorizontal: theme.base.space[4], fontSize: theme.base.text.sm },
  live: { padding: theme.base.space[4], gap: theme.base.space[2] },
  liveHead: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  liveFoot: { flexDirection: 'row', justifyContent: 'space-between', flexWrap: 'wrap', gap: theme.base.space[2] },
  strong: { flexShrink: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  pill: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.bold, borderWidth: 1, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], overflow: 'hidden' },
  pillStart: { alignSelf: 'flex-start' },
  track: { height: 6, borderRadius: theme.base.radius.full, overflow: 'hidden' },
  fill: { height: '100%', borderRadius: theme.base.radius.full },
  verdict: { padding: theme.base.space[4], gap: theme.base.space[2] },
  file: { gap: theme.base.space[4] },
  mono: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs },
}));
