import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Modal, Pressable, Text, View, useWindowDimensions } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { useRouter } from 'expo-router';
import * as Clipboard from 'expo-clipboard';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import {
  agentName, benchElapsed, benchRequestFailure, benchRequestPageDownload, continueBenchRun, errorText, fetchBenchDuelPage, fileAuthHeader, getBenchRequest,
  newerBenchRequest, pickBenchRequest, requestCounts, requestHalt, requestReady, requestReason, requestRun, requestVerdict, restartBenchRequest, stopBenchRun,
  type BenchRequest, type BenchRequestAnswer, type BenchRequestPick, type BenchRunSummary, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { toast } from '../../ui/Toast';
import { useNow } from '../../ui/useNow';
import { useDownload } from '../attachments/useDownload';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors } from '../config/colors';
import { keptSet, serverScope, useKept, useKeptPage } from '../config/keptState';
import { Segmented } from '../config/Segmented';
import { Button } from '../config/WhatsAppParts';
import { MachineHelp } from '../machines/MachineRows';
import { ANY_ORIENTATION } from '../tablet/orientationLock';
import { useBenchFeedStale } from './benchFeed';
import { Notice, Status, useBenchAction, useLoad, useOverview } from './benchLoad';
import { PageFrame, type DuelDevice, type DuelPageLoad } from './DuelPage';
import { DuelHeadline } from './DuelParts';
import { actionFailure, PausedCard, StopSheet, type Action } from './RunActions';

type Step = 'pick' | 'restart' | 'continue';
const PAGE_HEIGHT = 440;
// O passo de cada resposta não vem no evento, só na leitura.
const REREAD_MS = 30000;

/** Um pedido livre, da espera à escolha e aos nomes; a etapa é do servidor, e outro aparelho pode andar com ela. */
export function BenchRequestView({ server, runId }: { server: Server; runId: string }) {
  const { feed, data, active, reload: rereadOverview } = useOverview(server);
  const stale = useBenchFeedStale(server.id);
  const actedKey = useKeptPage('bench', serverScope(server))(`request:${runId}`);
  const [acted] = useKept<BenchRequest | null>(actedKey, null);
  const adopt = (next: BenchRequest) => keptSet<BenchRequest | null>(actedKey, (prev) => newerBenchRequest(prev, next), null);
  const [step, act] = useBenchAction<Step>(server, `request-step:${runId}`, () => reload(), {
    failure: (e) => {
      const failure = benchRequestFailure(e);
      if (failure.request) adopt(failure.request);
      return failure.text;
    },
    // A resposta já é o pedido depois da ação.
    reloadOn: 'error',
  });
  // A escolha daqui também gera aviso: só a revisão que a resposta dela não trouxe manda reler.
  const told = feed?.duel?.run_id === runId ? feed.duel.revision : 0;
  const reread = useRef(0);
  if (!step.busy && told > (acted?.revision ?? 0)) reread.current = told;
  const ended = feed?.finished?.run_id === runId ? feed.finished.state : '';
  const run = requestRun(runId, active, data?.interrupted, ...(data?.runs ?? []));
  const progress = run ? `${run.state}:${run.done}/${run.total}:${run.paused.length}:${run.dropped.length}` : '';
  const [load, reload] = useLoad<BenchRequest>(() => getBenchRequest(server, runId), `${server.id}|${server.baseUrl}|${runId}`,
    { refresh: `${reread.current}|${progress}|${ended}|${stale ? 'stale' : 'live'}`, failure: (e) => benchRequestFailure(e).text });
  const request = newerBenchRequest(load.kind === 'ok' ? load.data : null, acted);
  const creating = request?.stage === 'creating';
  useEffect(() => {
    if (!creating) return;
    const timer = setInterval(reload, REREAD_MS);
    return () => clearInterval(timer);
  }, [creating, reload]);
  const pages = usePages(server, runId);
  const [device, setDevice] = useState<DuelDevice>('phone');
  if (!request) return <Status load={load} retry={reload}>{() => null}</Status>;

  const refreshAll = () => { reload(); rereadOverview(); };
  const settle = (name: Step, work: () => Promise<BenchRequest>) => void act(name, async () => adopt(await work()));
  const answers = { server, request, pages, device, onDevice: setDevice, busy: step.busy !== null };
  return <>
    <Bubble request={request} />
    {step.error ? <Notice text={step.error} error /> : null}
    {request.stage === 'creating' ? <Creating server={server} request={request} run={run} continuing={step.busy === 'continue'} reload={refreshAll}
      onContinue={() => void act('continue', async () => { await continueBenchRun(server, runId); refreshAll(); })} />
      // Outra etapa ou outras letras: a resposta à vista volta ao começo.
      : request.stage === 'choosing' ? <Choosing key={`choosing:${request.revision}`} {...answers} onPick={(pick) => settle('pick', () => pickBenchRequest(server, runId, pick))} />
      : <Revealed key={`revealed:${request.revision}`} {...answers} restarting={step.busy === 'restart'} onRestart={() => settle('restart', () => restartBenchRequest(server, runId, request.revision))} />}
  </>;
}

/** O HTML de cada página, buscado na primeira vez em que ela aparece. */
function usePages(server: Server, runId: string) {
  const [loads, setLoads] = useState<Record<string, DuelPageLoad>>({});
  // O objeto do servidor muda a cada atualização da store e buscaria de novo.
  const from = useRef(server);
  from.current = server;
  const asked = useRef(new Set<string>());
  const read = useCallback((id: string) => {
    asked.current.add(id);
    const put = (load: DuelPageLoad) => setLoads((prev) => ({ ...prev, [id]: load }));
    put(null);
    fetchBenchDuelPage(from.current, runId, id).then((html) => put({ html }), (e: unknown) => put({ error: benchRequestFailure(e).text }));
  }, [runId]);
  const open = useCallback((id: string) => { if (!asked.current.has(id)) read(id); }, [read]);
  return { loads, read, open };
}
type Pages = ReturnType<typeof usePages>;

function Bubble({ request }: { request: BenchRequest }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const extras = [request.project ? m.bench_request_project({ name: request.project }) : '', ...request.files].filter(Boolean);
  return <View style={[styles.bubble, { backgroundColor: theme.tokens.bubbleUser }]}>
    <Text selectable style={[styles.body, { color: c.text }]}>{request.prompt}</Text>
    {extras.length ? <Text style={[styles.small, { color: c.muted }]}>{extras.join(' · ')}</Text> : null}
  </View>;
}

function Letter({ children }: { children: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={[styles.letter, { backgroundColor: c.text }]}><Text style={[styles.letterText, { color: theme.tokens.text.inverse }]}>{children}</Text></View>;
}

function AnswerCard({ label, head, mark, children }: { label: string; head: ReactNode; mark?: 'win' | 'lose'; children: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View accessibilityLabel={label} style={[styles.card, { borderColor: mark === 'win' ? theme.tokens.status.success : c.borderStrong }, mark === 'lose' && styles.lost]}>
    <View style={[styles.head, { borderBottomColor: c.border }]}>{head}</View>
    {children}
  </View>;
}

function Creating({ server, request, run, continuing, reload, onContinue }: {
  server: Server; request: BenchRequest; run: BenchRunSummary | null; continuing: boolean; reload: () => void; onContinue: () => void;
}) {
  const c = useSettingsColors();
  const [asking, setAsking] = useState(false);
  const [state, act] = useBenchAction<Action>(server, `stop:${request.run_id}`, reload, { failure: actionFailure });
  const now = useNow(true, REREAD_MS);
  const halt = requestHalt(request, run);
  const stopping = run?.state === 'stopping' || request.phase === 'stopping' || state.busy === 'stop';
  return <>
    <View style={styles.title}>
      <Text accessibilityRole="header" style={[styles.big, { color: c.text }]}>{requestReady(request)}</Text>
      {halt ? null : <Text style={[styles.body, { color: c.muted }]}>{m.bench_request_leave()}</Text>}
    </View>
    {state.error ? <Notice text={state.error} error /> : null}
    {halt ? <SectionCard icon="TriangleAlert" tone="danger" title={halt.title} subtitle={halt.why || undefined}><View style={styles.pad}>
      <Text style={[styles.small, { color: c.muted }]}>{run?.capped ? m.bench_mobile_continue_desktop() : m.bench_request_halted_note()}</Text>
      {/* Parado pelo teto de gasto, só um teto novo o faz andar, e ele se escolhe no computador. */}
      {run?.capped ? null : <Button label={m.native_bench_continue()} loading={continuing} onPress={onContinue} />}
    </View></SectionCard>
      : <Button kind="danger" label={stopping ? m.bench_mobile_stopping() : m.bench_mobile_stop()} loading={stopping} onPress={() => setAsking(true)} />}
    {run?.paused.map((p) => <PausedCard key={p.competitor} server={server} run={run} paused={p} reload={reload} />)}
    {request.answers.map((answer) => <WaitingAnswer key={answer.id} answer={answer} now={now} halted={!!halt} />)}
    {asking && !stopping && !halt ? <StopSheet kind="request" onClose={() => setAsking(false)}
      onConfirm={() => { setAsking(false); void act('stop', () => stopBenchRun(server, request.run_id)); }} /> : null}
  </>;
}

const STATES = { queue: m.bench_request_queued, working: m.bench_request_working, done: m.bench_request_ready, failed: m.bench_request_failed };

function WaitingAnswer({ answer, now, halted }: { answer: BenchRequestAnswer; now: number; halted: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { state } = answer;
  const time = state === 'working' && answer.since_ts !== null ? m.bench_mobile_since({ tempo: benchElapsed(now / 1000 - answer.since_ts) })
    : state === 'done' && answer.agent_s !== null ? benchElapsed(answer.agent_s) : '';
  // Parado, a que falta não tem hora para começar: o cartão de cima diz o que fazer.
  const waits = state === 'done' ? m.bench_request_wait_ready() : state === 'working' ? answer.step === 'page' ? m.bench_request_wait_page() : m.bench_request_wait_answer()
    : state === 'queue' && !halted ? m.bench_request_wait_queue() : '';
  return <AnswerCard label={m.bench_request_letter({ letter: answer.letter })} head={<>
    <Letter>{answer.letter}</Letter>
    <Text style={[styles.body, styles.grow, { color: c.muted }]}>{STATES[state]()}</Text>
    {time ? <Text style={[styles.small, { color: c.faint }]}>{time}</Text> : null}
  </>}>
    <View style={styles.wait}>
      {state === 'done' ? <Icon name="Check" size={24} color={theme.tokens.status.success} /> : state === 'working' ? <ActivityIndicator color={c.accent} />
        : state === 'failed' ? <Icon name="X" size={24} color={theme.tokens.status.warning} /> : null}
      {waits ? <Text style={[styles.body, styles.centered, { color: c.muted }]}>{waits}</Text> : null}
    </View>
  </AnswerCard>;
}

interface AnswersProps { server: Server; request: BenchRequest; pages: Pages; device: DuelDevice; onDevice: (device: DuelDevice) => void; busy: boolean }

function DevicePicker({ request, device, onDevice }: Pick<AnswersProps, 'request' | 'device' | 'onDevice'>) {
  if (!request.answers.some((a) => a.kind === 'page')) return null;
  return <Segmented<DuelDevice> label={m.bench_mobile_duel_device()} value={device} onChange={onDevice} minHeight={44}
    options={[{ v: 'pc', label: m.native_bench_duel_computer() }, { v: 'phone', label: m.native_bench_duel_phone() }]} />;
}

const LetterPicker = ({ answers, current, onChange }: { answers: BenchRequestAnswer[]; current: string; onChange: (id: string) => void }) =>
  <Segmented label={m.bench_request_answer()} value={current} onChange={onChange} minHeight={44}
    options={answers.map((a) => ({ v: a.id, label: a.letter, aria: m.bench_request_letter({ letter: a.letter }) }))} />;

/** O que o agente entregou. Antes da escolha, a que falhou só diz que não veio. */
function AnswerBody({ answer, pages, device }: { answer: BenchRequestAnswer; pages: Pages; device: DuelDevice }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const md = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const page = answer.state === 'done' && answer.kind === 'page' ? answer.id : null;
  const { open } = pages;
  useEffect(() => { if (page) open(page); }, [page, open]);
  if (answer.state !== 'done') {
    const reason = requestReason(answer);
    return <View style={styles.wait}><Text style={[styles.body, styles.centered, { color: c.muted }]}>
      {reason ? `${m.bench_request_failed()}: ${reason}` : m.bench_request_failed()}</Text></View>;
  }
  if (!page) return <View style={styles.pad}><EnrichedMarkdownText markdown={answer.text} markdownStyle={md} flavor="github" /></View>;
  const load = pages.loads[page] ?? null;
  if (load && 'error' in load) return <View style={styles.pad}>
    <Notice text={m.bench_request_page_failed({ letter: answer.letter, error: load.error })} error flush />
    <Button kind="ghost" label={m.bench_mobile_retry()} onPress={() => pages.read(page)} />
  </View>;
  return <PageFrame key={page} load={load} label={m.bench_request_letter({ letter: answer.letter })} device={device} height={PAGE_HEIGHT} />;
}

/** A página na tela inteira. */
function Enlarged({ answer, load, device, onClose }: { answer: BenchRequestAnswer; load: DuelPageLoad; device: DuelDevice; onClose: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const { height } = useWindowDimensions();
  const label = m.bench_request_letter({ letter: answer.letter });
  return <Modal visible animationType="slide" supportedOrientations={ANY_ORIENTATION} onRequestClose={onClose}>
    <View style={[styles.screen, { backgroundColor: theme.tokens.bg.base, paddingTop: insets.top }]}>
      <View style={[styles.head, { borderBottomColor: c.border }]}>
        <Letter>{answer.letter}</Letter>
        <Text numberOfLines={1} style={[styles.body, styles.grow, { color: c.text }]}>{answer.competitor?.name ?? label}</Text>
        <Pressable onPress={onClose} accessibilityRole="button" accessibilityLabel={m.native_close()} hitSlop={2} style={styles.round}><Icon name="X" size={20} color={c.text} /></Pressable>
      </View>
      <PageFrame load={load} label={label} device={device} height={Math.max(PAGE_HEIGHT / 2, height - insets.top - insets.bottom - 60)} />
    </View>
  </Modal>;
}

function EnlargeButton({ answer, pages, device }: { answer: BenchRequestAnswer; pages: Pages; device: DuelDevice }) {
  const c = useSettingsColors();
  const [open, setOpen] = useState(false);
  const load = pages.loads[answer.id];
  if (answer.kind !== 'page' || !load || !('html' in load)) return null;
  return <>
    <Pressable onPress={() => setOpen(true)} accessibilityRole="button" accessibilityLabel={m.bench_request_enlarge({ letter: answer.letter })} hitSlop={6}
      style={({ pressed }) => [styles.enlarge, { borderColor: c.borderStrong }, pressed && { backgroundColor: c.hover }]}>
      <Icon name="Maximize2" size={14} color={c.muted} /><Text style={[styles.small, { color: c.text }]}>{m.native_bench_duel_enlarge()}</Text>
    </Pressable>
    {open ? <Enlarged answer={answer} load={load} device={device} onClose={() => setOpen(false)} /> : null}
  </>;
}

function Choosing({ request, pages, device, onDevice, busy, onPick }: AnswersProps & { onPick: (pick: BenchRequestPick) => void }) {
  const c = useSettingsColors();
  const [current, setCurrent] = useState<string | null>(null);
  // Qual botão mostra a espera; o pedido de agora diz se há uma.
  const [picked, setPicked] = useState<string | null>(null);
  const pick = (choice: BenchRequestPick) => { setPicked(choice.answer ?? choice.choice); onPick(choice); };
  const waits = (name: string) => busy && picked === name;
  const ready = request.answers.filter((a) => a.state === 'done').length;
  const answer = request.answers.find((a) => a.id === current) ?? request.answers[0];
  if (!ready || !answer) return <>
    <Text accessibilityRole="header" style={[styles.big, { color: c.text }]}>{m.bench_request_nothing()}</Text>
    <Button label={m.bench_request_see_why()} loading={busy} onPress={() => pick({ choice: 'none', answer: null })} />
  </>;
  return <>
    <View style={styles.title}>
      <Text accessibilityRole="header" style={[styles.big, { color: c.text }]}>{m.bench_request_which()}</Text>
      <Text style={[styles.body, { color: c.muted }]}>{request.again ? m.bench_request_seen() : m.bench_request_names_later()}</Text>
    </View>
    <DevicePicker request={request} device={device} onDevice={onDevice} />
    <LetterPicker answers={request.answers} current={answer.id} onChange={setCurrent} />
    <AnswerCard key={answer.id} label={m.bench_request_letter({ letter: answer.letter })} head={<>
      <Letter>{answer.letter}</Letter><View style={styles.grow} /><EnlargeButton answer={answer} pages={pages} device={device} />
    </>}>
      <AnswerBody answer={answer} pages={pages} device={device} />
      {answer.state === 'done' ? <View style={[styles.foot, { borderTopColor: c.border }]}><View style={styles.half}>
        <Button label={m.bench_request_like({ letter: answer.letter })} disabled={busy && !waits(answer.id)} loading={waits(answer.id)} onPress={() => pick({ choice: 'answer', answer: answer.id })} />
      </View></View> : null}
    </AnswerCard>
    <View style={styles.pair}>
      {/* Sozinha, a resposta pronta não empata com ninguém. */}
      {ready > 1 ? <View style={styles.half}><Button kind="ghost" label={m.native_bench_duel_tie()} disabled={busy && !waits('tie')} loading={waits('tie')}
        onPress={() => pick({ choice: 'tie', answer: null })} /></View> : null}
      <View style={styles.half}><Button kind="ghost" label={m.bench_request_none()} disabled={busy && !waits('none')} loading={waits('none')} onPress={() => pick({ choice: 'none', answer: null })} /></View>
    </View>
  </>;
}

function Revealed({ server, request, pages, device, onDevice, busy, restarting, onRestart }: AnswersProps & { restarting: boolean; onRestart: () => void }) {
  const c = useSettingsColors();
  const router = useRouter();
  const won = request.pick?.answer ?? null;
  const [current, setCurrent] = useState<string | null>(won);
  const answer = request.answers.find((a) => a.id === current) ?? request.answers[0];
  const agent = answer?.competitor;
  const go = (params: Record<string, string>) => ({ pathname: '/config/bench', params: { server: server.id, ...params } }) as never;
  return <>
    <View style={styles.title}>
      <DuelHeadline>{requestVerdict(request)}</DuelHeadline>
      <Text style={[styles.body, { color: c.muted }]}>{requestCounts(request) ? m.bench_request_counts() : m.bench_request_not_counts()}</Text>
    </View>
    <View style={styles.pair}>
      {request.answers.some((a) => a.state === 'done') ? <View style={styles.half}><Button kind="ghost" label={m.bench_request_pick_again()} loading={restarting} disabled={busy && !restarting}
        onPress={onRestart} /></View> : null}
      <View style={styles.half}><Button label={m.bench_request_another()} disabled={busy} onPress={() => router.replace(go({ view: 'requests' }))} /></View>
    </View>
    <DevicePicker request={request} device={device} onDevice={onDevice} />
    {answer ? <>
      <LetterPicker answers={request.answers} current={answer.id} onChange={setCurrent} />
      <AnswerCard key={answer.id} label={m.bench_request_letter({ letter: answer.letter })} mark={won ? (answer.id === won ? 'win' : 'lose') : undefined} head={<>
        {agent?.harness ? <ProviderGlyph provider={agent.harness} size={30} /> : <Letter>{answer.letter}</Letter>}
        <View style={styles.grow}>
          <Text accessibilityRole="header" style={[styles.name, { color: c.text }]}>{agent?.name ?? m.bench_request_letter({ letter: answer.letter })}</Text>
          {agent ? <Text style={[styles.small, { color: c.faint }]}>{m.bench_request_made_by({ agent: agent.harness ? agentName(agent.harness) : agent.name, letter: answer.letter })}</Text> : null}
        </View>
        {answer.agent_s === null ? null : <Text style={[styles.small, { color: c.muted }]}>{benchElapsed(answer.agent_s)}</Text>}
      </>}>
        <AnswerBody answer={answer} pages={pages} device={device} />
        <View style={[styles.foot, { borderTopColor: c.border }]}>
          <View style={styles.half}><Button kind="ghost" label={m.bench_request_open_chat()} onPress={() => router.push(go({ view: 'request-chat', run: request.run_id, answer: answer.id }))} /></View>
          {answer.state === 'done' ? <View style={styles.half}><TakeButton server={server} runId={request.run_id} answer={answer} /></View> : null}
        </View>
      </AnswerCard>
    </> : null}
  </>;
}

/** Copiar o texto ou baixar a página. */
function TakeButton({ server, runId, answer }: { server: Server; runId: string; answer: BenchRequestAnswer }) {
  const download = useDownload();
  if (answer.kind !== 'page') return <Button kind="ghost" label={m.native_copy()}
    onPress={() => { Clipboard.setStringAsync(answer.text).then(() => toast.ok(m.toast_copiado()), (e: unknown) => toast.erro(errorText(e))); }} />;
  const take = async () => {
    try {
      // Só ao baixar: quem só lê a resposta não carrega o cache de arquivos.
      const done = await download.run(async (options) => (await import('../attachments/mediaCache'))
        .deliverFile(benchRequestPageDownload(server, runId, answer.id), fileAuthHeader(server), m.bench_request_download_name({ letter: answer.letter }), options));
      if (done === 'empty') toast.aviso(m.file_card_empty());
      else if (done === 'no-app') toast.erro(m.file_card_no_app());
    } catch (e) {
      // Cancelado por sair da tela.
      if ((e as Error | null)?.name !== 'AbortError') toast.erro(`${m.file_card_failed()}: ${errorText(e)}`);
    }
  };
  return <Button kind="ghost" label={m.bench_request_download()} loading={download.busy} onPress={() => void take()} />;
}

const styles = StyleSheet.create((theme) => ({
  bubble: { alignSelf: 'flex-end', maxWidth: '88%', paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3], gap: theme.base.space[1],
    borderRadius: theme.base.radius.xl, borderBottomRightRadius: theme.base.radius.sm },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  centered: { textAlign: 'center' },
  grow: { flex: 1, minWidth: 0 },
  title: { paddingHorizontal: theme.base.space[1], gap: theme.base.space[1] },
  big: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  card: { borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  lost: { opacity: 0.62 },
  head: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[2], borderBottomWidth: 1 },
  letter: { width: 30, height: 30, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  letterText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold },
  wait: { minHeight: 200, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], padding: theme.base.space[4] },
  pad: { padding: theme.base.space[4], gap: theme.base.space[2] },
  foot: { flexDirection: 'row', gap: theme.base.space[2], padding: theme.base.space[2], borderTopWidth: 1 },
  pair: { flexDirection: 'row', gap: theme.base.space[2] },
  half: { flex: 1, minWidth: 0 },
  enlarge: { minHeight: 32, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md },
  round: { width: 40, height: 40, alignItems: 'center', justifyContent: 'center' },
  screen: { flex: 1 },
}));
