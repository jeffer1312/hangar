import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useReducedMotion } from 'react-native-reanimated';
import { useRouter } from 'expo-router';
import {
  benchDuelFailure, duelAskTitle, duelLastVoted, duelNext, fetchBenchDuelPage, getBenchDuel, newerBenchDuel, restartBenchDuel, revealBenchDuel,
  undoBenchDuelVote, voteBenchDuel, type BenchDuel, type BenchDuelChoice, type BenchDuelMatch, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSettingsColors, withAlpha } from '../config/colors';
import { keptSet, serverScope, useKept, useKeptPage } from '../config/keptState';
import { Segmented } from '../config/Segmented';
import { Button } from '../config/WhatsAppParts';
import { MachineHelp } from '../machines/MachineRows';
import { Icon } from '../../ui/Icon';
import { useBenchFeed, useBenchFeedStale } from './benchFeed';
import { Notice, Status, useBenchAction, useLoad } from './benchLoad';
import { DuelPage, DuelThumb, type DuelDevice, type DuelPageLoad } from './DuelPage';
import { DuelVoteButtons } from './DuelParts';
import { DuelResult } from './DuelResult';

type Step = BenchDuelChoice | 'undo' | 'reveal' | 'restart';
/** O duelo à vista e, por um instante depois do voto, o que foi escolhido nele. Fica preso à tela enquanto o voto vai: o
 *  aviso do servidor pode chegar antes da resposta e trocaria a página. */
interface Shown { match: BenchDuelMatch; number: number; choice?: BenchDuelChoice }
const MARK_MS = 420;
const LETTERS = ['A', 'B', 'C', 'D'];

/** Um duelo de layout, do primeiro voto ao resultado; a etapa é do servidor, e outro aparelho pode andar com ela. */
export function BenchDuelView({ server, runId }: { server: Server; runId: string }) {
  const router = useRouter();
  const reduced = useReducedMotion();
  const feed = useBenchFeed(server.id);
  const stale = useBenchFeedStale(server.id);
  const actedKey = useKeptPage('bench', serverScope(server))(`duel:${runId}`);
  const [acted] = useKept<BenchDuel | null>(actedKey, null);
  const adopt = (next: BenchDuel) => keptSet<BenchDuel | null>(actedKey, (prev) => newerBenchDuel(prev, next), null);
  const [step, act] = useBenchAction<Step>(server, `duel-step:${runId}`, () => reload(), {
    failure: (e) => {
      const failure = benchDuelFailure(e);
      if (failure.duel) adopt(failure.duel);
      return failure.text;
    },
    // A resposta já é o duelo depois da ação.
    reloadOn: 'error',
  });
  const run = (name: Step, work: () => Promise<BenchDuel>) => void act(name, async () => adopt(await work()));
  // O voto daqui também gera aviso: só a revisão que a resposta dele não trouxe manda reler.
  const told = feed?.duel?.run_id === runId ? feed.duel.revision : 0;
  const reread = useRef(0);
  if (!step.busy && told > (acted?.revision ?? 0)) reread.current = told;
  const ended = feed?.finished?.run_id === runId ? feed.finished.state : '';
  // Continuar no computador só muda a rodada ativa.
  const working = feed?.active?.run_id === runId ? feed.active.state : '';
  const [load, reload] = useLoad<BenchDuel>(() => getBenchDuel(server, runId), `${server.id}|${server.baseUrl}|${runId}`,
    { refresh: `${reread.current}|${working}|${ended}|${stale ? 'stale' : 'live'}`, failure: (e) => benchDuelFailure(e).text });
  const [marked, setMarked] = useState<Shown | null>(null);
  useEffect(() => {
    if (!marked?.choice) return;
    const timer = setTimeout(() => setMarked(null), MARK_MS);
    return () => clearTimeout(timer);
  }, [marked]);

  const duel = newerBenchDuel(load.kind === 'ok' ? load.data : null, acted);
  if (!duel) return <Status load={load} retry={reload}>{() => null}</Status>;

  const vote = (shown: Shown, choice: BenchDuelChoice) => run(choice, async () => {
    setMarked(shown);
    try {
      const next = await voteBenchDuel(server, runId, shown.match.id, choice);
      setMarked(reduced ? null : { ...shown, choice });
      return next;
    } catch (e) {
      setMarked(null);
      throw e;
    }
  });
  const last = duelLastVoted(duel);
  const undo = last ? () => run('undo', () => undoBenchDuelVote(server, runId, last.id)) : null;
  const shown: Shown | null = marked ?? (duel.stage === 'voting' ? duelNext(duel) : null);
  const error = step.error ? <Notice text={step.error} error /> : null;

  if (shown) return <>
    {error}
    {duel.again ? <MachineHelp>{m.native_bench_duel_seen()}</MachineHelp> : null}
    <Voting server={server} duel={duel} shown={shown} busy={step.busy} onVote={(choice) => vote(shown, choice)} onUndo={undo} />
  </>;
  if (duel.stage === 'revealed') return <>
    {error}
    <DuelResult server={server} duel={duel} restarting={step.busy === 'restart'}
      onRanking={() => router.push({ pathname: '/config/bench', params: { server: server.id, view: 'ranking' } } as never)}
      onRestart={() => run('restart', () => restartBenchDuel(server, runId, duel.revision))} />
  </>;
  if (duel.stage === 'counted') return <>
    {error}
    <Counted server={server} duel={duel} busy={step.busy} onReveal={() => run('reveal', () => revealBenchDuel(server, runId))} onUndo={undo} />
  </>;
  return <>
    {error}
    <MachineHelp>{duel.phase === 'interrupted' || duel.phase === 'stopped' ? m.bench_mobile_duel_halted() : m.bench_mobile_duel_creating()}</MachineHelp>
  </>;
}

function FailedPages({ duel }: { duel: BenchDuel }) {
  const failed = duel.asks.reduce((sum, a) => sum + a.failed, 0);
  if (!failed) return null;
  return <MachineHelp>{failed === 1 ? m.native_bench_duel_failed_one({ count: '1' }) : m.native_bench_duel_failed({ count: String(failed) })}</MachineHelp>;
}

function Voting({ server, duel, shown, busy, onVote, onUndo }: {
  server: Server; duel: BenchDuel; shown: Shown; busy: Step | null; onVote: (choice: BenchDuelChoice) => void; onUndo: (() => void) | null;
}) {
  const c = useSettingsColors();
  // A escolha do tamanho vale para os duelos seguintes; a página à vista volta para a A em cada um.
  const [device, setDevice] = useState<DuelDevice>('phone');
  const [asking, setAsking] = useState(false);
  const ask = duel.asks.find((a) => a.id === shown.match.ask);
  const count = m.native_bench_duel_place({ n: String(shown.number), total: String(duel.total) });
  const title = m.native_bench_duel_ask_line({ title: duelAskTitle(shown.match.ask, ask?.title ?? '') });
  const locked = busy !== null || shown.choice !== undefined;
  // A mesma página entra em vários duelos do pedido: o HTML dela fica até o pedido mudar.
  const held = useRef({ ask: shown.match.ask, html: new Map<string, string>() });
  if (held.current.ask !== shown.match.ask) held.current = { ask: shown.match.ask, html: new Map() };
  return <>
    <View style={styles.head}>
      <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.native_bench_duel_which()}</Text>
      {ask?.prompt ? <Pressable onPress={() => setAsking((v) => !v)} accessibilityRole="button" accessibilityLabel={title} accessibilityState={{ expanded: asking }}
        hitSlop={6} style={styles.ask}>
        <Text style={[styles.body, styles.shrink, { color: c.muted }]}>{title}</Text>
        <Icon name={asking ? 'ChevronUp' : 'ChevronDown'} size={15} color={c.muted} />
      </Pressable> : <Text style={[styles.body, { color: c.muted }]}>{title}</Text>}
      {asking && ask ? <Text selectable style={[styles.body, styles.prompt, { color: c.text, backgroundColor: c.inset, borderColor: c.border }]}>{ask.prompt}</Text> : null}
    </View>
    <Pair key={shown.match.id} server={server} runId={duel.run_id} match={shown.match} held={held.current.html} choice={shown.choice} device={device} onDevice={setDevice} busy={busy} locked={locked}
      onVote={onVote} progress={<View style={[styles.steps, { gap: duel.matches.length > 20 ? 2 : 4 }]} accessible accessibilityRole="image" accessibilityLabel={count}>
        {duel.matches.map((x, i) => <View key={x.id} style={[styles.step, { backgroundColor: i === shown.number - 1 ? withAlpha(c.accent, 0.5) : x.vote ? c.accent : c.borderStrong }]} />)}
      </View>} />
    <View style={styles.foot}>
      <Text style={[styles.body, { color: c.muted }]}>{count}</Text>
      {onUndo ? <Pressable onPress={onUndo} disabled={locked} accessibilityRole="button" accessibilityLabel={m.bench_mobile_duel_undo()} accessibilityState={{ disabled: locked }}
        hitSlop={8} style={[styles.undo, locked && styles.off]}><Text style={[styles.body, { color: c.accentText }]}>{m.bench_mobile_duel_undo()}</Text></Pressable> : null}
    </View>
    <FailedPages duel={duel} />
  </>;
}

type Side = 'a' | 'b';

/** As duas páginas do duelo, buscadas juntas e mostradas uma por vez. `held`: o HTML das que já vieram. */
function Pair({ server, runId, match, held, choice, device, onDevice, busy, locked, onVote, progress }: {
  server: Server; runId: string; match: BenchDuelMatch; held: Map<string, string>; choice?: BenchDuelChoice; device: DuelDevice; onDevice: (d: DuelDevice) => void;
  busy: Step | null; locked: boolean; onVote: (choice: BenchDuelChoice) => void; progress: ReactNode;
}) {
  const { theme } = useUnistyles();
  const [side, setSide] = useState<Side>('a');
  const [pages, setPages] = useState<Record<Side, DuelPageLoad>>({ a: null, b: null });
  const [crashed, setCrashed] = useState<Record<Side, boolean>>({ a: false, b: false });
  const onCrash = useCallback((now: boolean) => setCrashed((prev) => ({ ...prev, [side]: now })), [side]);
  // A página recomeça ao voltar para o lado dela.
  const show = (next: Side) => { setSide(next); setCrashed((prev) => ({ ...prev, [next]: false })); };
  // O objeto do servidor muda a cada atualização da store e buscaria de novo.
  const from = useRef(server);
  from.current = server;
  const { a, b } = match;
  const read = useCallback((which: Side) => {
    const put = (load: DuelPageLoad) => setPages((prev) => ({ ...prev, [which]: load }));
    const page = which === 'a' ? a : b;
    const html = held.get(page);
    if (html !== undefined) { put({ html }); return; }
    put(null);
    fetchBenchDuelPage(from.current, runId, page).then((fresh) => { held.set(page, fresh); put({ html: fresh }); }, (e: unknown) => put({ error: benchDuelFailure(e).text }));
  }, [runId, a, b, held]);
  useEffect(() => { read('a'); read('b'); }, [read]);
  // Votar sem ter como abrir uma das duas não compara nada.
  const ready = (['a', 'b'] as const).every((s) => { const load = pages[s]; return !!load && 'html' in load && !crashed[s]; });
  const off = locked || !ready;
  const mark = choice === undefined ? undefined : choice === 'tie' || choice === side ? 'win' as const : 'lose' as const;
  const pageLabel = (s: Side) => m.bench_mobile_duel_page({ letra: s.toUpperCase() });
  return <>
    <View style={styles.switches}>
      <View style={styles.switch}><Segmented<Side> label={m.bench_mobile_duel_side()} value={side} onChange={show} minHeight={44}
        options={[{ v: 'a', label: pageLabel('a') }, { v: 'b', label: pageLabel('b') }]} /></View>
      <View style={styles.switch}><Segmented<DuelDevice> label={m.bench_mobile_duel_device()} value={device} onChange={onDevice} minHeight={44}
        options={[{ v: 'pc', label: m.bench_mobile_duel_pc(), aria: m.native_bench_duel_computer() }, { v: 'phone', label: m.bench_mobile_duel_phone(), aria: m.native_bench_duel_phone() }]} /></View>
    </View>
    {progress}
    <DuelPage key={side} load={pages[side]} letter={side.toUpperCase()} device={device} mark={mark} onCrash={onCrash} />
    {(['a', 'b'] as const).map((s) => {
      const load = pages[s];
      return load && 'error' in load ? <View key={s} style={styles.failure}>
        <Text accessibilityRole="alert" selectable style={[styles.body, { color: theme.tokens.status.error }]}>
          {m.bench_mobile_duel_page_failed({ letra: s.toUpperCase(), motivo: load.error })}</Text>
        <Button kind="ghost" label={m.bench_mobile_retry()} onPress={() => read(s)} />
      </View> : null;
    })}
    <DuelVoteButtons off={off} busy={busy} onVote={onVote} />
  </>;
}

function Counted({ server, duel, busy, onReveal, onUndo }: {
  server: Server; duel: BenchDuel; busy: Step | null; onReveal: () => void; onUndo: (() => void) | null;
}) {
  const c = useSettingsColors();
  const [unsupported, setUnsupported] = useState(false);
  const minis = (duel.asks.find((a) => a.pages.length)?.pages ?? []).slice(0, LETTERS.length);
  return <>
    <View style={styles.done}>
      <Text accessibilityRole="header" style={[styles.big, { color: c.text }]}>{duel.total ? m.native_bench_duel_votes_in() : m.native_bench_tab_duel()}</Text>
      <Text style={[styles.body, styles.centered, { color: c.muted }]}>{duel.total ? m.native_bench_duel_votes_in_sub() : m.bench_mobile_duel_no_matches()}</Text>
    </View>
    {minis.length ? <View style={styles.minis}>{minis.map((page, i) => <View key={page} style={styles.mini}>
      <DuelThumb server={server} runId={duel.run_id} page={page} label={LETTERS[i]} onUnsupported={() => setUnsupported(true)} />
    </View>)}</View> : null}
    {unsupported ? <MachineHelp>{m.native_bench_duel_no_image()}</MachineHelp> : null}
    <Button label={m.native_bench_duel_reveal()} loading={busy === 'reveal'} disabled={busy === 'undo'} onPress={onReveal} />
    {onUndo ? <Button kind="ghost" label={m.native_bench_duel_review_last()} loading={busy === 'undo'} disabled={busy === 'reveal'} onPress={onUndo} /> : null}
    <FailedPages duel={duel} />
  </>;
}

const styles = StyleSheet.create((theme) => ({
  head: { paddingHorizontal: theme.base.space[1], gap: theme.base.space[1] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  big: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, textAlign: 'center' },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  centered: { textAlign: 'center' },
  shrink: { flexShrink: 1 },
  ask: { minHeight: 32, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  prompt: { padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md, overflow: 'hidden' },
  switches: { flexDirection: 'row', gap: theme.base.space[2] },
  switch: { flex: 1, minWidth: 0 },
  steps: { flexDirection: 'row' },
  step: { flex: 1, height: 4, borderRadius: theme.base.radius.full },
  failure: { gap: theme.base.space[2] },
  foot: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', paddingHorizontal: theme.base.space[1], gap: theme.base.space[3] },
  undo: { minHeight: 44, justifyContent: 'center' },
  off: { opacity: 0.5 },
  done: { paddingTop: theme.base.space[6], gap: theme.base.space[1.5] },
  minis: { flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'center', gap: theme.base.space[3] },
  mini: { width: 150 },
}));
