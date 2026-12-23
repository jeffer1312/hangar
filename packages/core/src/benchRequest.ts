// O pedido livre da bancada (`/api/bench/requests`): a pessoa escreve ou fala um pedido, cada agente responde uma vez e ela
// escolhe a resposta de que mais gostou sem saber de quem é. Também a troca de agente, que a Nova comparação do desktop já faz.
import { apiFetchForServer, getAntigravityAccountsForServer, getCodexAccountsForServer, listClaudeConfigsForServer, modelOptionsForServer } from './api';
import {
  benchReady, benchRunActive, readRequestChoice, readRequestStage, readRunState,
  type BenchRequestChoice, type BenchRequestStage, type BenchRequestSummary, type BenchRunState, type BenchRunSummary,
} from './bench';
import { benchDuelFailure, duelReason, readDuelCompetitor, type BenchDuelCompetitor } from './benchDuel';
import { count, isObj, list, num, obj, oneOf, str, strs } from './benchRead';
import { errorText } from './errosApi';
import { baseOf } from './rota';
import type { Server } from './servers';
import { EFFORT_LEVELS } from './sessionOptions';
import type { ChatEvent } from './types';
import * as m from './paraglide/messages';

export const BENCH_REQUEST_MIN_AGENTS = 2;
export const BENCH_REQUEST_MAX_AGENTS = 6;
export const BENCH_REQUEST_DEFAULT_AGENTS = 4;
export const BENCH_REQUEST_MAX_TEXT = 8000;
export const BENCH_REQUEST_MAX_FILES = 10;

export type BenchAnswerState = 'queue' | 'working' | 'done' | 'failed';
/** `competitor`, `reason` e o gasto só entram depois da escolha; `kind` e `text`, com todas prontas. */
export interface BenchRequestAnswer {
  id: string; letter: string; state: BenchAnswerState; step: 'answer' | 'page' | null; since_ts: number | null; agent_s: number | null;
  kind: 'page' | 'text' | null; text: string; reason: string | null; competitor: BenchDuelCompetitor | null; usd: number | null; usd_partial: boolean;
}
export interface BenchRequestPick { choice: BenchRequestChoice; answer: string | null }
export interface BenchRequest {
  run_id: string; phase: BenchRunState; stage: BenchRequestStage;
  /** Cresce a cada gravação da escolha: entre duas respostas, vale a maior. */
  revision: number;
  /** Já houve outra escolha neste pedido, com os nomes à vista. */
  again: boolean;
  prompt: string; project: string | null; files: string[]; pick: BenchRequestPick | null; answers: BenchRequestAnswer[];
}

/** A letra é a ordem em que o servidor manda as respostas. */
export const requestLetter = (index: number) => String.fromCharCode(65 + index);

export function parseBenchRequest(raw: unknown): BenchRequest {
  const o = obj(raw);
  const stage = readRequestStage(o.stage);
  const [revealed, ready] = [stage === 'revealed', stage !== 'creating'];
  const pick = obj(o.pick);
  const choice = readRequestChoice(pick.choice);
  return {
    run_id: str(o.run_id), phase: readRunState(o.phase), stage, revision: count(o.revision), again: o.again === true,
    prompt: str(o.prompt), project: str(o.project) || null, files: strs(o.files),
    pick: revealed && choice ? { choice, answer: str(pick.answer) || null } : null,
    answers: list(o.answers, (a) => a).filter((a) => str(a.id)).map((a, i): BenchRequestAnswer => ({
      id: str(a.id), letter: requestLetter(i), state: oneOf(a.state, ['queue', 'working', 'done', 'failed'] as const, 'queue'),
      step: a.step === 'answer' || a.step === 'page' ? a.step : null, since_ts: num(a.since_ts), agent_s: num(a.agent_s) || null,
      kind: ready && (a.kind === 'page' || a.kind === 'text') ? a.kind : null, text: ready ? str(a.text) : '',
      // Nome que chegue antes da hora não entra: a tela não tem como mostrá-lo.
      reason: revealed ? str(a.reason) || null : null, competitor: revealed && isObj(a.competitor) ? readDuelCompetitor(a.competitor) : null,
      usd: revealed ? num(a.usd) : null, usd_partial: revealed && a.usd_partial === true,
    })),
  };
}

export const newerBenchRequest = (a: BenchRequest | null, b: BenchRequest | null): BenchRequest | null =>
  (!a || !b ? a ?? b : b.revision > a.revision ? b : a);

const SLOW_MS = 20000;
const path = (...parts: string[]) => ['/api/bench/requests', ...parts.map(encodeURIComponent)].join('/');
const post = (body: unknown): RequestInit => ({ method: 'POST', body: JSON.stringify(body) });
const call = (server: Server, url: string, init?: RequestInit) => apiFetchForServer<unknown>(server, url, init, SLOW_MS).then(parseBenchRequest);

export const getBenchRequest = (server: Server, runId: string) => call(server, path(runId));
/** Escolher já revela os nomes. */
export const pickBenchRequest = (server: Server, runId: string, pick: BenchRequestPick) =>
  call(server, path(runId, 'pick'), post(pick.choice === 'answer' ? { choice: 'answer', answer: pick.answer } : { choice: pick.choice }));
/** Escolher de novo, com letras novas; a revisão evita duas em dois toques. */
export const restartBenchRequest = (server: Server, runId: string, revision: number) => call(server, path(runId, 'restart'), post({ revision }));
export const getBenchRequestChat = (server: Server, runId: string, answerId: string): Promise<ChatEvent[]> =>
  apiFetchForServer<unknown>(server, path(runId, 'answers', answerId, 'chat'), undefined, SLOW_MS)
    .then((raw) => { const { events } = obj(raw); return Array.isArray(events) ? events.filter(isObj) as unknown as ChatEvent[] : []; });
/** Começa de novo só o que faltou da rodada parada no meio. */
export const continueBenchRun = (server: Server, runId: string): Promise<void> =>
  apiFetchForServer<unknown>(server, `/api/bench/runs/${encodeURIComponent(runId)}/continue`, { method: 'POST' }, SLOW_MS).then(() => undefined);
/** A página como o agente a escreveu; a que a tela desenha vem com a trava de rede. */
export const benchRequestPageDownload = (server: Server, runId: string, answerId: string) =>
  `${baseOf(server)}/api/bench/duels/${encodeURIComponent(runId)}/pages/${encodeURIComponent(answerId)}?raw=1`;

// ── Rascunho.

export interface BenchRequestFile { file: string; name: string }
export interface BenchRequestDraft { competitors: string[]; text: string; project: string | null; files: BenchRequestFile[] }
/** `request_id`: o do próximo pedido, o mesmo a cada toque até ele começar; `null` no servidor de antes do pedido livre. */
export interface BenchDraft { revision: number; request_id: string | null; request: BenchRequestDraft; run_competitors: string[] }

export function parseBenchDraft(raw: unknown): BenchDraft {
  const o = obj(raw);
  const request = obj(o.new_request);
  return {
    revision: count(o.revision), request_id: str(o.ask_request_id) || null, run_competitors: strs(obj(o.new_run).competitors),
    request: {
      competitors: strs(request.competitors), text: str(request.text), project: str(request.project) || null,
      files: list(request.files, (f) => ({ file: str(f.file), name: str(f.name) || str(f.file) })).filter((f) => f.file),
    },
  };
}

export const getBenchDraft = (server: Server) => apiFetchForServer<unknown>(server, '/api/bench/draft', undefined, SLOW_MS).then(parseBenchDraft);
export const saveBenchRequestDraft = (server: Server, revision: number, draft: BenchRequestDraft) =>
  apiFetchForServer<unknown>(server, '/api/bench/draft', { method: 'PUT', body: JSON.stringify({ expected_revision: revision, new_request: draft }) }, SLOW_MS)
    .then(parseBenchDraft);
/** O rascunho de agora, quando outro aparelho gravou antes. */
export function benchDraftConflict(e: unknown): BenchDraft | null {
  const { code, envelope } = (e ?? {}) as { code?: string; envelope?: { params?: unknown } };
  const { draft } = obj(envelope?.params);
  return code === 'bench_draft_conflict' && isObj(draft) ? parseBenchDraft(draft) : null;
}

/** O id do pedido começado. */
export const startBenchRequest = (server: Server, requestId: string, draft: BenchRequestDraft): Promise<string> =>
  apiFetchForServer<unknown>(server, path(), post({
    request_id: requestId, competitors: draft.competitors, text: draft.text.trim(),
    ...(draft.project ? { project: draft.project } : {}), ...(draft.files.length ? { files: draft.files } : {}),
  }), SLOW_MS).then((raw) => {
    const id = str(obj(raw).run_id);
    if (!id) throw new Error(m.native_invalid_response());
    return id;
  });

/** Por que o pedido ainda não pode ir; sem texto não há o que explicar, e o botão só fica apagado. */
export type BenchRequestBlock = 'empty' | 'long' | 'agents' | null;
export function requestBlock(text: string, agents: readonly string[]): BenchRequestBlock {
  if ([...text.trim()].length > BENCH_REQUEST_MAX_TEXT) return 'long';
  if (agents.length < BENCH_REQUEST_MIN_AGENTS) return 'agents';
  return text.trim() ? null : 'empty';
}

// ── Agentes.

export interface BenchAgentEntry { id: string; name: string; harness: string; model: string; effort: string | null; account: string | null; engine: string | null }
/** `query`: como o catálogo de modelos chama a conta, que no Antigravity não é o valor gravado no agente. */
export interface BenchAgentAccount { value: string; label: string; isDefault: boolean; query: string }
export interface BenchAgentModel { value: string; label: string; efforts: string[] }
export type BenchAgentChange =
  | { kind: 'model'; harness: string; model: BenchAgentModel }
  | { kind: 'account'; account: BenchAgentAccount }
  | { kind: 'effort'; effort: string | null };
export interface BenchVariant { harness: string; model: string; model_label: string; effort: string | null; account: string | null; account_label: string | null; from: string | null }

/** Os que a bancada sabe rodar. */
export const BENCH_HARNESSES = ['claude', 'codex', 'antigravity'] as const;
const LEVELS = EFFORT_LEVELS.claude;

export const getBenchAgents = (server: Server): Promise<BenchAgentEntry[]> =>
  apiFetchForServer<unknown>(server, '/api/bench/competitors', undefined, SLOW_MS).then((raw) => list(obj(raw).competitors, (c) => ({
    id: str(c.id), name: str(c.name) || str(c.model) || str(c.id), harness: str(c.harness), model: str(c.model),
    effort: str(c.effort) || null, account: str(c.account) || null, engine: str(c.engine) || null,
  })).filter((c) => c.id));

/** Os agentes do pedido: os que ele já tem; senão, os da Nova comparação completados até quatro. Quem saiu da lista do
 *  servidor não entra. `lastRun`: os da última comparação, para quando ela ainda não tem rascunho. */
export function requestAgents(draft: BenchDraft, roster: readonly BenchAgentEntry[], lastRun: readonly string[] = []): string[] {
  const known = (ids: readonly string[]) => [...new Set(ids)].filter((id) => roster.some((entry) => entry.id === id));
  const chosen = known(draft.request.competitors);
  if (chosen.length) return chosen.slice(0, BENCH_REQUEST_MAX_AGENTS);
  const base = known(draft.run_competitors);
  return known([...(base.length ? base : lastRun), ...roster.map((entry) => entry.id)]).slice(0, BENCH_REQUEST_DEFAULT_AGENTS);
}

export async function getBenchAgentAccounts(server: Server, harness: string): Promise<BenchAgentAccount[]> {
  if (harness === 'codex') return (await getCodexAccountsForServer(server)).map((a) => ({ value: a.id, label: a.name || a.id, isDefault: a.is_default === true, query: a.id }));
  if (harness === 'antigravity') return (await getAntigravityAccountsForServer(server)).contas
    .map((a) => ({ value: a.pasta, label: a.padrao ? m.native_bench_agent_default_account() : a.id, isDefault: a.padrao, query: a.id }));
  return (await listClaudeConfigsForServer(server)).map((a) => ({ value: a.path, label: a.label || a.path, isDefault: a.active, query: a.path }));
}

/** Sem `account`, o catálogo da conta padrão. */
export async function getBenchAgentModels(server: Server, harness: string, account: BenchAgentAccount | null = null): Promise<BenchAgentModel[]> {
  const { models } = await modelOptionsForServer(server, harness, null, harness === 'claude' ? account?.query : null, harness === 'claude' ? null : account?.query);
  return models.filter((x) => x.id !== 'default')
    .map((x) => ({ value: x.provider ? `${x.provider}/${x.id}` : x.id, label: x.name || x.id, efforts: x.efforts ?? [] }));
}

const samePath = (a: string, b: string) => a.replace(/\/+$/, '') === b.replace(/\/+$/, '');
/** A conta do agente na lista; sem conta gravada, a padrão. */
export const agentAccount = (accounts: readonly BenchAgentAccount[], value: string | null) =>
  accounts.find((a) => (value ? samePath(a.value, value) : a.isDefault)) ?? null;

/** Os níveis que o servidor aceita, na ordem: os do modelo; sem eles, os fixos do agente. */
export function agentEfforts(harness: string, model: BenchAgentModel | null | undefined): string[] {
  const levels = model?.efforts.length ? model.efforts : harness === 'antigravity' ? [] : LEVELS;
  return LEVELS.filter((level) => levels.includes(level));
}

/** O corpo que pede ao servidor o agente daquela combinação, que ele acha ou cria. `hint`: quanto os outros pensam, para o
 *  novo nascer igual. */
export function agentVariant(entry: BenchAgentEntry | null, change: BenchAgentChange, modelLabel: string, accounts: readonly BenchAgentAccount[], hint: string | null = null): BenchVariant | null {
  const label = (account: string | null) => (account ? agentAccount(accounts, account)?.label ?? null : null);
  if (change.kind === 'model') {
    // Motor de fora só vale com o modelo dele: trocar o modelo larga o motor.
    const same = entry && entry.harness === change.harness && !entry.engine ? entry : null;
    const effort = entry?.effort ?? hint;
    const account = same?.account ?? null;
    return { harness: change.harness, model: change.model.value, model_label: change.model.label,
      effort: effort && agentEfforts(change.harness, change.model).includes(effort) ? effort : null, account, account_label: label(account), from: same?.id ?? null };
  }
  if (!entry) return null;
  const kept = { harness: entry.harness, model: entry.model, model_label: modelLabel, from: entry.id };
  if (change.kind === 'effort') return { ...kept, effort: change.effort, account: entry.account, account_label: label(entry.account) };
  // A padrão do Codex e do Antigravity é a sem conta.
  const account = entry.harness === 'claude' || !change.account.isDefault ? change.account.value : null;
  return { ...kept, effort: entry.effort, account, account_label: account ? change.account.label : null };
}

/** O agente que o servidor devolveu, montado do pedido: ele aparece sem esperar a lista ser relida. */
export async function makeBenchVariant(server: Server, variant: BenchVariant, old: BenchAgentEntry | null): Promise<BenchAgentEntry> {
  const made = obj(await apiFetchForServer<unknown>(server, '/api/bench/competitors/variant', post(variant), SLOW_MS));
  const id = str(made.id);
  if (!id) throw new Error(m.native_invalid_response());
  const engine = old && variant.from === old.id && old.harness === variant.harness && old.model === variant.model ? old.engine : null;
  return { id, name: str(made.name) || variant.model_label, harness: variant.harness, model: variant.model, effort: variant.effort, account: variant.account, engine };
}

/** "Opus 5.6" vira a família "opus" na versão 5.6. */
function family(label: string): { name: string; version: number[] } {
  const words: string[] = [];
  let version: number[] = [];
  for (const word of label.split(/[ -]/).filter(Boolean)) {
    if (!version.length && /^\d[\d.]*$/.test(word)) version = word.split('.').filter(Boolean).map(Number);
    else words.push(word.toLowerCase());
  }
  return { name: words.join(' '), version };
}
const older = (a: number[], b: number[]) => {
  for (let i = 0; i < Math.max(a.length, b.length); i += 1) if ((a[i] ?? -1) !== (b[i] ?? -1)) return (a[i] ?? -1) < (b[i] ?? -1);
  return false;
};
/** Os modelos de agora e os anteriores: de cada família, a versão mais nova e as que já estão no pedido. */
export function splitModels(models: readonly BenchAgentModel[], used: readonly string[]): { now: BenchAgentModel[]; before: BenchAgentModel[] } {
  const families = models.map((x) => family(x.label));
  const newest = (i: number) => !families.some((f) => f.name === families[i].name && older(families[i].version, f.version));
  const kept = models.map((x, i) => used.includes(x.value) || newest(i));
  return { now: models.filter((_, i) => kept[i]), before: models.filter((_, i) => !kept[i]) };
}

// ── Frases.

const REFUSALS = new Map<string, () => string>(Object.entries({
  bench_duel_vote_conflict: m.native_bench_request_other_device,
  bench_duel_stale: m.native_bench_request_changed,
  bench_duel_revealed: m.native_bench_request_changed,
  bench_duel_not_revealed: m.native_bench_request_changed,
  bench_duel_not_ready: m.bench_request_not_ready,
  bench_run_not_found: m.native_bench_request_gone,
  bench_run_active: m.native_bench_new_one_at_a_time,
  bench_run_not_active: m.bench_request_ended,
}));

/** A frase da recusa e, quando o servidor manda, o pedido como ele está agora. */
export function benchRequestFailure(e: unknown): { text: string; request: BenchRequest | null } {
  const { status, code, envelope } = (e ?? {}) as { status?: number; code?: string; envelope?: { params?: unknown } };
  const held = obj(envelope?.params).duel;
  const request = isObj(held) ? parseBenchRequest(held) : null;
  const known = code ? REFUSALS.get(code)?.() : undefined;
  if (known) return { text: known, request };
  // Servidor de antes do pedido livre não conhece a rota.
  if (status === 405 || (status === 404 && (!code || code === 'not_found'))) return { text: m.native_bench_request_old_server(), request };
  return { text: benchDuelFailure(e).text || errorText(e), request };
}

/** Servidor com a bancada, mas de antes da troca de agente. */
export function agentFailure(e: unknown): string {
  const { status, code } = (e ?? {}) as { status?: number; code?: string };
  if (status === 405 || (status === 404 && (!code || code === 'not_found'))) return m.native_bench_agent_old_server();
  return m.native_bench_agent_failed({ erro: benchDuelFailure(e).text });
}

export function requestReady(request: Pick<BenchRequest, 'answers'>): string {
  return benchReady(request.answers.filter((a) => a.state === 'done').length, request.answers.length);
}

/** "Você preferiu o X", "Deu empate" ou "Nenhuma serviu". */
export function requestVerdict(request: BenchRequest): string {
  if (request.pick?.choice === 'tie') return m.native_bench_request_tie();
  if (request.pick?.choice !== 'answer') return m.native_bench_request_none();
  const won = request.answers.find((a) => a.id === request.pick?.answer);
  return m.native_bench_request_won({ name: won?.competitor?.name || (won ? m.native_bench_request_letter({ letter: won.letter }) : '') });
}

/** Se a escolha entra no ranking: "nenhuma serviu" não entra, e uma resposta sozinha não venceu ninguém. */
export const requestCounts = (request: BenchRequest): boolean =>
  !!request.pick && request.pick.choice !== 'none' && request.answers.filter((a) => a.state === 'done').length > 1;

/** Em que pé está um pedido na lista. */
export function requestLine(request: BenchRequestSummary): string {
  if (request.picked) return request.picked.choice === 'tie' ? m.native_bench_request_tie() : request.picked.choice === 'none' ? m.native_bench_request_none()
    : m.native_bench_request_won({ name: request.picked.name });
  if (request.stage !== 'creating') return m.native_bench_request_to_pick();
  if (request.phase === 'stopped') return m.bench_mobile_stopped();
  return request.phase === 'interrupted' ? m.bench_mobile_interrupted() : benchReady(request.answers_done, request.agents);
}

/** Por que uma resposta não veio; antes da escolha o motivo não chega. */
export const requestReason = (answer: Pick<BenchRequestAnswer, 'reason'>): string =>
  (answer.reason === 'answer_missing' ? m.bench_request_reason_missing() : answer.reason ? duelReason(answer.reason) : '');

/** A rodada deste pedido no evento ou na leitura da bancada: quem está pausado e por que ela parou. */
export function requestRun(runId: string, ...runs: (BenchRunSummary | null | undefined)[]): BenchRunSummary | null {
  return runs.find((run) => run?.run_id === runId) ?? null;
}

/** O que segura a rodada, quando ela não está andando. */
export function requestHalt(request: Pick<BenchRequest, 'phase' | 'stage'>, run: BenchRunSummary | null): { title: string; why: string } | null {
  if (request.stage !== 'creating' || benchRunActive(request.phase) || request.phase === 'done' || request.phase === 'unknown') return null;
  return { title: request.phase === 'stopped' ? m.native_bench_request_stopped() : m.native_bench_request_halted(), why: run?.error ?? '' };
}
