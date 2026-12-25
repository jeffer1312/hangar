import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, Modal, Pressable, Text, View, useWindowDimensions } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { useFocusEffect, useRouter } from 'expo-router';
import * as Clipboard from 'expo-clipboard';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import {
  benchElapsed, benchRequestFailure, benchRequestPageDownload, continueBenchRun, errorText, fetchBenchDuelPage, fileAuthHeader, getBenchRequest, getBenchRun,
  pickBenchRequest, requestCounts, requestHalt, requestReady, requestReason, requestVerdict, restartBenchRequest, stopBenchRun,
  type BenchRequest, type BenchRequestAnswer, type BenchRequestPick, type BenchRunDetail, type BenchRunSummary, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { useNow } from '../../ui/useNow';
import { useDownload } from '../attachments/useDownload';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors } from '../config/colors';
import { Segmented } from '../config/Segmented';
import { Button } from '../config/WhatsAppParts';
import { ANY_ORIENTATION } from '../tablet/orientationLock';
import { Notice, Status, useBallot, useBenchAction, useLoad, useOverview } from './benchLoad';
import type { Load } from './BenchParts';
import { PageFrame, type DuelDevice, type DuelPageLoad } from './DuelPage';
import { DuelHeadline } from './DuelParts';
import { AnswerCard, AnswerFoot, Letter, MadeBy, PromptBubble } from './RequestParts';
import { actionFailure, PausedCard, StopSheet, type Action } from './RunActions';

type Step = 'pick' | 'restart' | 'continue';
const PAGE_HEIGHT = 440;
// O passo de cada resposta não vem no evento, só na leitura.
const REREAD_MS = 30000;
const failure = (e: unknown) => {
  const { text, request } = benchRequestFailure(e);
  return { text, ballot: request };
};

/** Um pedido livre, da espera à escolha e aos nomes; a etapa é do servidor, e outro aparelho pode andar com ela. */
export function BenchRequestView({ server, runId }: { server: Server; runId: string }) {
  const { data, active, reload: rereadOverview } = useOverview(server);
  // A lista de comparações não traz pedido.
  const listed = [active, data?.interrupted].find((x) => x?.run_id === runId) ?? null;
  const progress = listed ? `${listed.state}:${listed.done}/${listed.total}:${listed.paused.length}:${listed.dropped.length}` : '';
  const { ballot: request, load, reload, step, act } = useBallot<BenchRequest, Step>(server, runId, { name: 'request', read: getBenchRequest, failure, refresh: progress });
  // Parado, não há passo novo para ler.
  const halted = !!request && !!requestHalt(request, null);
  const working = request?.stage === 'creating' && !halted;
  useFocusEffect(useCallback(() => {
    if (!working) return;
    const timer = setInterval(reload, REREAD_MS);
    return () => clearInterval(timer);
  }, [working, reload]));
  // O resumo só traz a última interrompida, e pode falhar: sem ela, o motivo da parada vem do detalhe da rodada.
  const [detail, rereadDetail] = useLoad<BenchRunDetail>(halted && !listed ? () => getBenchRun(server, runId) : null, `${server.id}|${server.baseUrl}|${runId}`,
    { refresh: `${halted}|${!!listed}`, failure: (e) => failure(e).text });
  const run = listed ?? (halted && detail.kind === 'ok' ? detail.data.summary : null);
  const reason = halted && !listed ? detail : null;
  const pages = usePages(server, runId);
  const [device, setDevice] = useState<DuelDevice>('phone');
  if (!request) return <Status load={load} retry={reload}>{() => null}</Status>;

  const refreshAll = () => { reload(); rereadOverview(); };
  const answers = { server, request, pages, device, onDevice: setDevice, busy: step.busy !== null };
  return <>
    <PromptBubble prompt={request.prompt}
      extras={[request.project ? m.native_bench_request_project({ name: request.project }) : '', ...request.files].filter(Boolean).join(' · ')} />
    {step.error ? <Notice text={step.error} error /> : null}
    {request.stage === 'creating' ? <Creating server={server} request={request} run={run} reason={reason} rereadReason={rereadDetail} continuing={step.busy === 'continue'} reload={refreshAll}
      onContinue={() => act('continue', async () => { await continueBenchRun(server, runId); refreshAll(); return null; })} />
      // Outra etapa ou outras letras: a resposta à vista volta ao começo.
      : request.stage === 'choosing' ? <Choosing key={`choosing:${request.revision}`} {...answers} onPick={(pick) => act('pick', () => pickBenchRequest(server, runId, pick))} />
      : <Revealed key={`revealed:${request.revision}`} {...answers} restarting={step.busy === 'restart'} onRestart={() => act('restart', () => restartBenchRequest(server, runId, request.revision))} />}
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

function Creating({ server, request, run, reason, rereadReason, continuing, reload, onContinue }: {
  server: Server; request: BenchRequest; run: BenchRunSummary | null; reason: Load<BenchRunDetail> | null; rereadReason: () => void; continuing: boolean; reload: () => void; onContinue: () => void;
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
      {halt ? null : <Text style={[styles.body, { color: c.muted }]}>{m.native_bench_request_leave()}</Text>}
    </View>
    {state.error ? <Notice text={state.error} error /> : null}
    {halt ? <SectionCard icon="TriangleAlert" tone="danger" title={halt.title} subtitle={halt.why || undefined}><View style={styles.pad}>
      {/* Sem saber por que parou, não se oferece o Continuar: parado pelo teto de gasto, só um teto novo o faz andar, e ele se escolhe no computador. */}
      {reason?.kind === 'error' ? <>
        <Notice text={reason.text} error flush />
        <Button kind="ghost" label={m.bench_mobile_retry()} onPress={rereadReason} />
      </> : <>
        <Text style={[styles.small, { color: c.muted }]}>{run?.capped ? m.bench_mobile_continue_desktop() : m.native_bench_request_halted_note()}</Text>
        {run?.capped ? null : <Button label={m.native_bench_continue()} loading={continuing || reason?.kind === 'loading'} onPress={onContinue} />}
      </>}
    </View></SectionCard>
      : <View style={styles.start}><Button kind="danger" label={stopping ? m.bench_mobile_stopping() : m.bench_mobile_stop()} loading={stopping} onPress={() => setAsking(true)} /></View>}
    {run?.paused.map((p) => <PausedCard key={p.competitor} server={server} run={run} paused={p} reload={reload} />)}
    {request.answers.map((answer) => <WaitingAnswer key={answer.id} answer={answer} now={now} halted={!!halt} />)}
    {asking && !stopping && !halt ? <StopSheet kind="request" onClose={() => setAsking(false)}
      onConfirm={() => { setAsking(false); void act('stop', () => stopBenchRun(server, request.run_id)); }} /> : null}
  </>;
}

const STATES = { queue: m.native_bench_request_queued, working: m.native_bench_request_working, done: m.native_bench_request_ready, failed: m.native_bench_request_failed };

function WaitingAnswer({ answer, now, halted }: { answer: BenchRequestAnswer; now: number; halted: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { state } = answer;
  const time = state === 'working' && answer.since_ts !== null ? m.bench_mobile_since({ tempo: benchElapsed(now / 1000 - answer.since_ts) })
    : state === 'done' && answer.agent_s !== null ? benchElapsed(answer.agent_s) : '';
  // Parado, a que falta não tem hora para começar: o cartão de cima diz o que fazer.
  const waits = state === 'done' ? m.native_bench_request_wait_ready() : state === 'working' ? answer.step === 'page' ? m.native_bench_request_wait_page() : m.native_bench_request_wait_answer()
    : state === 'queue' && !halted ? m.native_bench_request_wait_queue() : '';
  return <AnswerCard label={m.native_bench_request_letter({ letter: answer.letter })} head={<>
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
    options={answers.map((a) => ({ v: a.id, label: a.letter, aria: m.native_bench_request_letter({ letter: a.letter }) }))} />;

/** O que o agente entregou. Antes da escolha, a que falhou só diz que não veio. */
function AnswerBody({ answer, pages, device, onCrash }: { answer: BenchRequestAnswer; pages: Pages; device: DuelDevice; onCrash?: (crashed: boolean) => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const md = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const page = answer.state === 'done' && answer.kind === 'page' ? answer.id : null;
  const { open } = pages;
  useEffect(() => { if (page) open(page); }, [page, open]);
  if (answer.state !== 'done') {
    const reason = requestReason(answer);
    return <View style={styles.wait}><Text style={[styles.body, styles.centered, { color: c.muted }]}>
      {reason ? `${m.native_bench_request_failed()}: ${reason}` : m.native_bench_request_failed()}</Text></View>;
  }
  if (!page) return <View style={styles.pad}><EnrichedMarkdownText markdown={answer.text} markdownStyle={md} flavor="github" /></View>;
  const load = pages.loads[page] ?? null;
  if (load && 'error' in load) return <View style={styles.pad}>
    <Notice text={m.bench_request_page_failed({ letter: answer.letter, error: load.error })} error flush />
    <Button kind="ghost" label={m.bench_mobile_retry()} onPress={() => pages.read(page)} />
  </View>;
  return <PageFrame key={page} load={load} label={m.native_bench_request_letter({ letter: answer.letter })} device={device} height={PAGE_HEIGHT} onCrash={onCrash} />;
}

/** A página na tela inteira. */
function Enlarged({ answer, load, device, onClose }: { answer: BenchRequestAnswer; load: DuelPageLoad; device: DuelDevice; onClose: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const { height } = useWindowDimensions();
  const label = m.native_bench_request_letter({ letter: answer.letter });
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
    <Pressable onPress={() => setOpen(true)} accessibilityRole="button" accessibilityLabel={m.native_bench_request_enlarge({ letter: answer.letter })} hitSlop={6}
      style={({ pressed }) => [styles.enlarge, { borderColor: c.borderStrong }, pressed && { backgroundColor: c.hover }]}>
      <Icon name="Maximize2" size={14} color={c.muted} /><Text style={[styles.small, { color: c.text }]}>{m.native_bench_duel_enlarge()}</Text>
    </Pressable>
    {open ? <Enlarged answer={answer} load={load} device={device} onClose={() => setOpen(false)} /> : null}
  </>;
}

function Choosing({ request, pages, device, onDevice, busy, onPick }: AnswersProps & { onPick: (pick: BenchRequestPick) => void }) {
  const c = useSettingsColors();
  const [current, setCurrent] = useState<string | null>(null);
  const [crashed, setCrashed] = useState(false);
  // Trocar de letra recomeça a página.
  const show = (id: string) => { setCurrent(id); setCrashed(false); };
  // Qual botão mostra a espera; o pedido de agora diz se há uma.
  const [picked, setPicked] = useState<string | null>(null);
  const pick = (choice: BenchRequestPick) => { setPicked(choice.answer ?? choice.choice); onPick(choice); };
  const waits = (name: string) => busy && picked === name;
  const ready = request.answers.filter((a) => a.state === 'done').length;
  const answer = request.answers.find((a) => a.id === current) ?? request.answers[0];
  const load = answer && pages.loads[answer.id];
  // A página que não abriu, ou que caiu, ainda não foi vista.
  const seen = answer?.kind !== 'page' || (!!load && 'html' in load && !crashed);
  if (!ready || !answer) return <>
    <Text accessibilityRole="header" style={[styles.big, { color: c.text }]}>{m.native_bench_request_nothing()}</Text>
    <Button label={m.native_bench_request_see_why()} loading={busy} onPress={() => pick({ choice: 'none', answer: null })} />
  </>;
  return <>
    <View style={styles.title}>
      <Text accessibilityRole="header" style={[styles.big, { color: c.text }]}>{m.native_bench_request_which()}</Text>
      <Text style={[styles.body, { color: c.muted }]}>{request.again ? m.native_bench_request_seen() : m.native_bench_request_names_later()}</Text>
    </View>
    <DevicePicker request={request} device={device} onDevice={onDevice} />
    <LetterPicker answers={request.answers} current={answer.id} onChange={show} />
    <AnswerCard key={answer.id} label={m.native_bench_request_letter({ letter: answer.letter })} head={<>
      <Letter>{answer.letter}</Letter><View style={styles.grow} /><EnlargeButton answer={answer} pages={pages} device={device} />
    </>}>
      <AnswerBody answer={answer} pages={pages} device={device} onCrash={setCrashed} />
      {answer.state === 'done' ? <AnswerFoot><View style={styles.half}>
        <Button label={m.native_bench_request_like({ letter: answer.letter })} disabled={!seen || (busy && !waits(answer.id))} loading={waits(answer.id)} onPress={() => pick({ choice: 'answer', answer: answer.id })} />
      </View></AnswerFoot> : null}
    </AnswerCard>
    <View style={styles.pair}>
      {/* Sozinha, a resposta pronta não empata com ninguém. */}
      {ready > 1 ? <View style={styles.half}><Button kind="ghost" label={m.native_bench_duel_tie()} disabled={busy && !waits('tie')} loading={waits('tie')}
        onPress={() => pick({ choice: 'tie', answer: null })} /></View> : null}
      <View style={styles.half}><Button kind="ghost" label={m.native_bench_request_none()} disabled={busy && !waits('none')} loading={waits('none')} onPress={() => pick({ choice: 'none', answer: null })} /></View>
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
      <Text style={[styles.body, { color: c.muted }]}>{requestCounts(request) ? m.native_bench_request_counts() : m.native_bench_request_not_counts()}</Text>
    </View>
    <View style={styles.pair}>
      {request.answers.some((a) => a.state === 'done') ? <View style={styles.half}><Button kind="ghost" label={m.native_bench_request_pick_again()} loading={restarting} disabled={busy && !restarting}
        onPress={onRestart} /></View> : null}
      <View style={styles.half}><Button label={m.native_bench_request_another()} disabled={busy} onPress={() => router.replace(go({ view: 'requests' }))} /></View>
    </View>
    <DevicePicker request={request} device={device} onDevice={onDevice} />
    {answer ? <>
      <LetterPicker answers={request.answers} current={answer.id} onChange={setCurrent} />
      <AnswerCard key={answer.id} label={m.native_bench_request_letter({ letter: answer.letter })} mark={won ? (answer.id === won ? 'win' : 'lose') : undefined} head={<>
        {agent ? <MadeBy harness={agent.harness} name={agent.name} letter={answer.letter} seconds={answer.agent_s} /> : <Letter>{answer.letter}</Letter>}
      </>}>
        <AnswerBody answer={answer} pages={pages} device={device} />
        <AnswerFoot>
          <View style={styles.half}><Button kind="ghost" label={m.native_bench_request_open_chat()} onPress={() => router.push(go({ view: 'request-chat', run: request.run_id, answer: answer.id }))} /></View>
          {answer.state === 'done' ? <View style={styles.half}><TakeButton server={server} runId={request.run_id} answer={answer} /></View> : null}
        </AnswerFoot>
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
        .deliverFile(benchRequestPageDownload(server, runId, answer.id), fileAuthHeader(server), m.native_bench_request_download_name({ letter: answer.letter }), options));
      if (done === 'empty') toast.aviso(m.file_card_empty());
      else if (done === 'no-app') toast.erro(m.file_card_no_app());
    } catch (e) {
      // Cancelado por sair da tela.
      if ((e as Error | null)?.name !== 'AbortError') toast.erro(`${m.file_card_failed()}: ${errorText(e)}`);
    }
  };
  return <Button kind="ghost" label={m.native_bench_request_download()} loading={download.busy} onPress={() => void take()} />;
}

const styles = StyleSheet.create((theme) => ({
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  centered: { textAlign: 'center' },
  grow: { flex: 1, minWidth: 0 },
  title: { paddingHorizontal: theme.base.space[1], gap: theme.base.space[1] },
  big: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  head: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[2], borderBottomWidth: 1 },
  wait: { minHeight: 200, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], padding: theme.base.space[4] },
  pad: { padding: theme.base.space[4], gap: theme.base.space[2] },
  start: { flexDirection: 'row' },
  pair: { flexDirection: 'row', gap: theme.base.space[2] },
  half: { flex: 1, minWidth: 0 },
  enlarge: { minHeight: 32, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md },
  round: { width: 40, height: 40, alignItems: 'center', justifyContent: 'center' },
  screen: { flex: 1 },
}));
