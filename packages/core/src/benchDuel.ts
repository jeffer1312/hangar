// O duelo de layout da bancada (`/api/bench/duels`) no celular: votar sem saber quem fez, ver o resultado e o ranking.
// Começar um duelo é do desktop.
import { apiFetchForServer, failureWithCode, fileAuthHeader } from './api';
import { benchCost, readDuelStage, readRunState, type BenchDuelStage, type BenchRunState } from './bench';
import { count, isObj, list, num, obj, str, strs } from './benchRead';
import { errorText } from './errosApi';
import { joinList } from './format';
import { baseOf } from './rota';
import type { Server } from './servers';
import * as m from './paraglide/messages';

export type BenchDuelChoice = 'a' | 'b' | 'tie';
/** `pages`: só os ids, sem dizer de quem são. `failed`: páginas que ficaram fora da votação. */
export interface BenchDuelAsk { id: string; title: string; prompt: string; pages: string[]; failed: number }
export interface BenchDuelMatch { id: string; ask: string; a: string; b: string; vote: BenchDuelChoice | null }
export interface BenchDuelFailure { ask: string; reason: string }
export interface BenchDuelCompetitor { id: string; name: string; harness: string; engine: string | null; model: string; effort: string | null }
export interface BenchDuelResult {
  competitor: BenchDuelCompetitor; position: number; wins: number; ties: number; losses: number; points: number;
  agent_s: number | null; usd: number | null; usd_partial: boolean;
  pages: { ask: string; page: string }[]; failed: BenchDuelFailure[];
  /** A página que representa o agente no cartão; `null` quando nenhuma dele ficou pronta. */
  thumb: string | null;
}
export interface BenchDuel {
  run_id: string; phase: BenchRunState; stage: BenchDuelStage;
  /** Cresce a cada gravação: entre duas respostas, vale a maior. */
  revision: number;
  voted: number; total: number; asks: BenchDuelAsk[]; matches: BenchDuelMatch[]; last_vote: string | null;
  /** Já houve outra votação destas páginas, com os nomes revelados no fim. */
  again: boolean;
  /** Só depois de revelar. */
  results: BenchDuelResult[] | null;
}
export interface BenchDuelRankingRow {
  position: number; name: string; harness: string; engine: string | null; model: string;
  /** Só quando o mesmo modelo aparece com mais de um. */
  effort: string | null;
  pct: number; duels: number;
}
/** `unreadable`: duelos de fora porque o servidor não conseguiu ler os votos. */
export interface BenchDuelRanking { rows: BenchDuelRankingRow[]; votes: number; unreadable: number }

const CHOICES = ['a', 'b', 'tie'] as const;
const vote = (v: unknown): BenchDuelChoice | null => (CHOICES.includes(v as BenchDuelChoice) ? (v as BenchDuelChoice) : null);

export function readDuelCompetitor(v: unknown): BenchDuelCompetitor {
  const c = obj(v);
  return { id: str(c.id), name: str(c.name) || str(c.id), harness: str(c.harness), engine: str(c.engine) || null, model: str(c.model), effort: str(c.effort) || null };
}

function result(o: Record<string, unknown>): BenchDuelResult {
  const pages = list(o.pages, (p) => ({ ask: str(p.ask), page: str(p.page) })).filter((p) => p.page);
  return {
    competitor: readDuelCompetitor(o.competitor),
    position: Math.max(1, count(o.position)), wins: count(o.wins), ties: count(o.ties), losses: count(o.losses), points: num(o.points) ?? 0,
    // Zero é a soma de nada medido.
    agent_s: num(o.agent_s) || null, usd: num(o.usd), usd_partial: o.usd_partial === true, pages,
    failed: list(o.failed, (f) => ({ ask: str(f.ask), reason: str(f.reason) })), thumb: str(o.thumb) || pages[0]?.page || null,
  };
}

export function parseBenchDuel(raw: unknown): BenchDuel {
  const o = obj(raw);
  const stage = readDuelStage(o.stage);
  const matches = list(o.matches, (x) => ({ id: str(x.id), ask: str(x.ask), a: str(x.a), b: str(x.b), vote: vote(x.vote) })).filter((x) => x.id && x.a && x.b);
  return {
    run_id: str(o.run_id), phase: readRunState(o.phase), stage, revision: count(o.revision), again: o.again === true,
    voted: num(o.voted) ?? matches.filter((x) => x.vote).length, total: num(o.total) ?? matches.length,
    asks: list(o.asks, (a) => ({ id: str(a.id), title: str(a.title), prompt: str(a.prompt), pages: strs(a.pages), failed: count(a.failed) })),
    matches, last_vote: str(o.last_vote) || null,
    // Nome que chegue antes da hora não entra: a tela não tem como mostrá-lo.
    results: stage === 'revealed' ? list(o.results, result).sort((p, q) => p.position - q.position) : null,
  };
}

export function parseBenchDuelRanking(raw: unknown): BenchDuelRanking {
  const o = obj(raw);
  return {
    rows: list(o.rows, (r) => ({
      position: Math.max(1, count(r.position)), name: str(r.name) || str(r.model), harness: str(r.harness), engine: str(r.engine) || null, model: str(r.model),
      effort: str(r.effort) || null, pct: Math.min(100, Math.max(0, num(r.pct) ?? 0)), duels: count(r.duels),
    })),
    votes: count(o.votes), unreadable: count(o.unreadable),
  };
}

const SLOW_MS = 20000;
// O servidor desenha uma imagem por vez.
const SHOT_MS = 60000;
export const duelPath = (...parts: string[]) => ['/api/bench/duels', ...parts.map(encodeURIComponent)].join('/');
const call = (server: Server, url: string, init?: RequestInit) => apiFetchForServer<unknown>(server, url, init, SLOW_MS).then(parseBenchDuel);

export const getBenchDuel = (server: Server, runId: string) => call(server, duelPath(runId));
export const voteBenchDuel = (server: Server, runId: string, matchId: string, choice: BenchDuelChoice) =>
  call(server, duelPath(runId, 'votes', matchId), { method: 'PUT', body: JSON.stringify({ choice }) });
/** O servidor só desfaz o último voto. */
export const undoBenchDuelVote = (server: Server, runId: string, matchId: string) => call(server, duelPath(runId, 'votes', matchId), { method: 'DELETE' });
export const revealBenchDuel = (server: Server, runId: string) => call(server, duelPath(runId, 'reveal'), { method: 'POST' });
/** Outra votação das mesmas páginas; a revisão evita duas em dois toques. */
export const restartBenchDuel = (server: Server, runId: string, revision: number) =>
  call(server, duelPath(runId, 'restart'), { method: 'POST', body: JSON.stringify({ revision }) });
export const getBenchDuelRanking = (server: Server) => apiFetchForServer<unknown>(server, duelPath('ranking'), undefined, SLOW_MS).then(parseBenchDuelRanking);

/** O HTML de uma página, buscado fora dela: o token vai no cabeçalho deste pedido e nunca chega a quem a desenha. */
export async function fetchBenchDuelPage(server: Server, runId: string, pageId: string): Promise<string> {
  let res: Response;
  try {
    res = await fetch(baseOf(server) + duelPath(runId, 'pages', pageId), { headers: fileAuthHeader(server), signal: AbortSignal.timeout(SLOW_MS) });
  } catch (cause) {
    // O texto do sistema para rede e prazo sai em inglês.
    throw new Error(m.chat_historico_sem_resposta(), { cause });
  }
  if (!res.ok) throw await failureWithCode(res);
  return res.text();
}

/** A imagem do começo da página, na largura de computador: a miniatura não mostra mais que isso. */
export const benchDuelShot = (server: Server, runId: string, pageId: string) =>
  ({ uri: `${baseOf(server)}${duelPath(runId, 'pages', pageId, 'shot')}?width=1280&top=1`, headers: fileAuthHeader(server) });

/** O componente de imagem não diz por que falhou; o servidor diz. `unsupported`: lá não há como desenhar, e repetir não
 *  adianta. `ready`: agora ela sai. */
export async function benchDuelShotState(server: Server, runId: string, pageId: string): Promise<'ready' | 'unsupported' | 'failed'> {
  const { uri, headers } = benchDuelShot(server, runId, pageId);
  try {
    const res = await fetch(uri, { headers, signal: AbortSignal.timeout(SHOT_MS) });
    if (res.ok) return 'ready';
    return (await failureWithCode(res)).code === 'bench_duel_no_image' ? 'unsupported' : 'failed';
  } catch {
    return 'failed';
  }
}

const REFUSALS = new Map<string, () => string>(Object.entries({
  bench_duel_vote_conflict: m.native_bench_duel_other_device,
  bench_duel_revealed: m.native_bench_duel_changed,
  bench_duel_not_last_vote: m.native_bench_duel_changed,
  bench_duel_votes_missing: m.native_bench_duel_changed,
  bench_duel_stale: m.native_bench_duel_changed,
  bench_duel_not_revealed: m.native_bench_duel_changed,
  bench_duel_not_ready: m.bench_mobile_duel_creating,
  bench_run_not_found: m.native_bench_duel_gone,
}));

/** A frase da recusa e, quando o servidor manda, o duelo como ele está agora. */
export function benchDuelFailure(e: unknown): { text: string; duel: BenchDuel | null } {
  const { status, code, envelope } = (e ?? {}) as { status?: number; code?: string; envelope?: { msg?: unknown; params?: unknown } };
  const held = obj(envelope?.params).duel;
  const duel = isObj(held) ? parseBenchDuel(held) : null;
  const known = code ? REFUSALS.get(code)?.() : undefined;
  if (known) return { text: known, duel };
  // Servidor de antes do duelo não conhece a rota.
  if (status === 404 && (!code || code === 'not_found')) return { text: m.bench_mobile_duel_old_server(), duel };
  const said = typeof envelope?.msg === 'string' ? envelope.msg : '';
  // A leitura da página põe o status na frente do texto do servidor.
  return { text: said || (e instanceof Error && e.message ? e.message.replace(/^\d{3}: (?=.)/, '') : errorText(e)), duel };
}

/** Entre o que a tela leu e o que a ação devolveu, o mais novo; vale também para o pedido livre. */
export function newerRevision<T extends { revision: number }>(a: T | null, b: T | null): T | null {
  if (!a || !b) return a ?? b;
  return b.revision > a.revision ? b : a;
}

/** O próximo duelo sem voto e o número dele, na ordem que o servidor sorteou. */
export function duelNext(duel: BenchDuel): { match: BenchDuelMatch; number: number } | null {
  const at = duel.matches.findIndex((x) => !x.vote);
  return at < 0 ? null : { match: duel.matches[at], number: at + 1 };
}
/** O voto que dá para desfazer: o último a chegar, que com dois aparelhos pode não ser o último da ordem. */
export const duelLastVoted = (duel: BenchDuel): BenchDuelMatch | null => duel.matches.find((x) => x.id === duel.last_vote) ?? null;

// ── Frases.

const ASK_TITLES = new Map<string, () => string>(Object.entries({
  'duel-pricing': m.native_bench_duel_ask_pricing,
  'duel-sales': m.native_bench_duel_ask_sales,
  'duel-signup': m.native_bench_duel_ask_signup,
  'duel-festival': m.native_bench_duel_ask_festival,
  'duel-booking': m.native_bench_duel_ask_booking,
  'duel-delivery': m.native_bench_duel_ask_delivery,
}));
/** O título do pedido no idioma do app; pedido que o app não conhece sai com o texto do servidor. */
export const duelAskTitle = (id: string, title: string) => ASK_TITLES.get(id)?.() ?? (title || id);

type Counted = (p: { count: string }) => string;
const plural = (n: number, one: Counted, many: Counted) => (n === 1 ? one : many)({ count: String(n) });
export const duelCount = (n: number) => plural(n, m.native_bench_duel_count_one, m.native_bench_duel_count_many);

/** "1 vitória, 1 empate, 1 derrota": só o que houve. */
export function duelScore(r: Pick<BenchDuelResult, 'wins' | 'ties' | 'losses'>): string {
  return [
    r.wins ? plural(r.wins, m.native_bench_duel_win_one, m.native_bench_duel_win_many) : '',
    r.ties ? plural(r.ties, m.native_bench_duel_tie_one, m.native_bench_duel_tie_many) : '',
    r.losses ? plural(r.losses, m.native_bench_duel_loss_one, m.native_bench_duel_loss_many) : '',
  ].filter(Boolean).join(', ') || m.native_bench_duel_no_vote();
}

/** O gasto do agente em todas as páginas; `null` sem preço conhecido. */
export function duelCost(r: Pick<BenchDuelResult, 'usd' | 'usd_partial'>): string | null {
  return r.usd === null ? null : benchCost(r.usd, r.usd_partial);
}

const ALL_TIED = new Map<number, () => string>([[2, m.bench_mobile_duel_all_tied_two], [3, m.bench_mobile_duel_all_tied_three], [4, m.native_bench_duel_all_tied_four]]);

/** Quem a pessoa preferiu, ou o empate no topo. */
export function duelVerdict(duel: BenchDuel): string {
  const rows = duel.results ?? [];
  const played = rows.filter((r) => r.wins + r.ties + r.losses > 0);
  if (!played.length) return m.native_bench_duel_undecided();
  const top = played.filter((r) => r.position === played[0].position);
  if (top.length === 1) return (duel.asks.length > 1 ? m.native_bench_duel_won_many : m.native_bench_duel_won_one)({ name: top[0].competitor.name });
  const all = top.length === rows.length ? ALL_TIED.get(top.length) : undefined;
  return all?.() ?? m.native_bench_duel_top_tied({ names: joinList(top.map((r) => r.competitor.name)) });
}

const REASONS = new Map<string, () => string>(Object.entries({
  page_missing: m.native_bench_duel_reason_missing,
  page_not_file: m.native_bench_duel_reason_not_file,
  page_too_large: m.native_bench_duel_reason_too_large,
  page_not_html: m.native_bench_duel_reason_not_html,
  session_not_closed: m.native_bench_duel_reason_not_closed,
  account_limit: m.native_bench_duel_reason_limit,
  agent_error: m.native_bench_duel_reason_agent,
  answer_missing: m.native_bench_duel_reason_answer,
  setup_error: m.native_bench_duel_reason_setup,
  invalid: m.native_bench_duel_reason_invalid,
}));
/** Por que um agente ficou sem entregar; motivo que o app não conhece sai como veio. */
export const duelReason = (reason: string) => REASONS.get(reason)?.() ?? (reason || m.native_bench_duel_reason_invalid());
/** "Painel de vendas: não entregou a página". */
export function duelFailureLine(duel: Pick<BenchDuel, 'asks'>, failure: BenchDuelFailure): string {
  const ask = duelAskTitle(failure.ask, duel.asks.find((a) => a.id === failure.ask)?.title ?? '');
  return `${ask}: ${duelReason(failure.reason)}`;
}
