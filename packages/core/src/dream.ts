import { apiFetchForServer } from './api';
import { apiEnv, type EventSourceLike } from './apiEnv';
import { baseOf } from './rota';
import type { Server } from './servers';
import { fmtWhen } from './format';
import { isMissingRoute } from './pluginUi';
import type { MemoryModelOption } from './privateMemory';
import * as m from './paraglide/messages';

export interface DreamConfig {
  enabled: boolean;
  /** Mascarada; devolvida igual no PUT, mantém a chave gravada. */
  api_key: string;
  hour: string;
  project_cap_usd: number;
  month_cap_usd: number | null;
  /** Id da máquina que sonha, o mesmo em todas. */
  machine: string;
  /** Passada que escreve o arquivo global de preferências; nasce desligada. */
  user_memory: boolean;
  /** Como entra um projeto da memória privada que ainda não tem escolha (os que aparecem depois). */
  new_projects_enabled: boolean;
  new_projects_mode: DreamMode;
  /** Pastas escolhidas para os projetos que sonham, absolutas na máquina que sonha; o PUT troca a lista inteira. Servidor antigo não manda. */
  project_folders?: string[];
  /** Só na resposta do PUT que acrescentou pasta: como foi a procura dos projetos delas. */
  project_folders_scan?: 'done' | 'partial' | 'running';
  /** Modelo e esforço do Claude que sonha (`effort` `null` = padrão do modelo). Servidor antigo não manda nenhum dos quatro. */
  model?: string;
  effort?: string | null;
  models?: MemoryModelOption[];
  /** Quem revê as notas antes do Claude; com ele, o modelo do Sonho só entra se esse falhar. */
  first_writer?: 'openrouter' | 'api' | 'codex' | null;
  /** Id deste servidor, para casar a escolha com a lista de servidores do app. */
  this_machine: string;
}
export type DreamConfigPatch = Partial<Omit<DreamConfig, 'this_machine' | 'models' | 'first_writer' | 'project_folders_scan'>>;
export type DreamMode = 'key' | 'account';
export interface DreamProject {
  /** `new_sessions` `null` = contagem desconhecida; o fato fica de fora. `count_error`: por que não deu para contar. */
  /** `path`: pasta do projeto que o registro da memória lembra, absoluta; `null` quando não lembra. */
  id: string; name: string; path?: string | null; machines: string[]; new_sessions: number | null; enabled: boolean; mode: DreamMode;
  last_dream_at: string | null; last_cost_usd: number; last_run_id: string | null; last_error: string | null; needs_confirm: boolean;
  /** A pasta escolhida em que ele mora. */
  folder?: string | null;
  /** Fora de todas as pastas escolhidas; sem nenhuma escolhida, nunca. */
  outside?: boolean;
  count_error?: string | null;
}
export interface DreamMonth { month: string; key_usd: number; account_usd: number }
export interface DreamSuggestion { text: string; conflicts_with: string }
export interface DreamStatus {
  private_memory?: boolean;
  projects: DreamProject[]; month: DreamMonth; running: string | null; progress?: DreamProgress | null; suggestions: DreamSuggestion[]; last_round_at: string | null;
}
export type DreamProjectStage = 'queued' | 'reading' | 'analyzing' | 'organizing' | 'writing' | 'done' | 'failed' | 'skipped' | 'stopped';
export interface DreamProjectProgress {
  /** `user` = a passada da memória do usuário. */
  id: string; name: string; status: DreamProjectStage; calls_total: number; calls_done: number; cost_usd: number;
  error: string | null; notes: { new: number; changed: number; removed: number } | null;
}
export interface DreamProgress {
  run_id: string; started_at: string; last_activity_at: string; spent_usd: number; stopping: boolean;
  current: number | null; projects: DreamProjectProgress[];
}
export interface DreamCallMeta {
  n: number; kind: 'analyzer' | 'organizer' | 'user'; label: string; model: string; status: 'running' | 'done' | 'failed';
  started_at: string; ended_at: string | null; cost_usd: number | null; error: string | null; steps: number;
}
export type DreamStep =
  | { kind: 'text'; text: string }
  | { kind: 'tool'; tool: string; target: string | null; detail: string | null };
export interface DreamCall { meta: DreamCallMeta; prompt: string; steps: DreamStep[] }
export const DREAM_USER_PROJECT = 'user';
/** `retired`: as notas de `after` que a rodada arquivou; servidor de antes não manda. */
export interface DreamPlace {
  machine: string; root: string; dir: string | null;
  before: Record<string, string>; after: Record<string, string>; written: boolean; error: string | null; retired?: string[];
}
/** `dropped`: o que a conferência recusou, com o motivo; servidor de antes não manda. */
export interface DreamRunProject { project: string; at: string; cost_usd: number; places: DreamPlace[]; dropped?: string[] }
export interface DreamRun { run_id: string; projects: DreamRunProject[] }
export interface DreamUndoResult { project: string; machine: string; root: string; ok: boolean; error: string | null }
export interface DreamProjectPatch { enabled?: boolean; mode?: DreamMode; alias_of?: string }
export type DreamProjectsPatch = Omit<DreamProjectPatch, 'alias_of'>;
/** Uma rodada na página da memória; `at` em segundos Unix. */
export interface DreamRunSummary { run_id: string; at: number; projects: number; cost_usd: number; notes: { new: number; changed: number; removed: number } }
export interface DreamRuns { runs: DreamRunSummary[]; month: DreamMonth; month_cap_usd: number | null }

const json = (method: string, body: unknown): RequestInit => ({ method, body: JSON.stringify(body) });
export const getDreamConfig = (server: Server) => apiFetchForServer<DreamConfig>(server, '/api/dream/config');
export const putDreamConfig = (server: Server, patch: DreamConfigPatch) => apiFetchForServer<DreamConfig>(server, '/api/dream/config', json('PUT', patch));
/** 20 s, como no app do computador: a contagem de um acervo grande passa dos 8 s de costume. */
export const getDreamStatus = (server: Server) => apiFetchForServer<DreamStatus>(server, '/api/dream/status', undefined, 20_000);
export const startDream = (server: Server, project?: string) => apiFetchForServer<{ run_id: string }>(server, '/api/dream/run', json('POST', project ? { project } : {}));
/** Rodadas desde `since` (segundos Unix), a mais nova primeiro; sem ele, todas as guardadas. */
export const getDreamRuns = (server: Server, since?: number) =>
  apiFetchForServer<DreamRuns>(server, `/api/dream/runs${since === undefined ? '' : `?since=${Math.floor(since)}`}`);
export const getDreamRun = (server: Server, runId: string) => apiFetchForServer<DreamRun>(server, `/api/dream/runs/${encodeURIComponent(runId)}`);
/** Com `project`, só aquele projeto volta: a rodada da noite cobre vários. */
export const undoDreamRun = (server: Server, runId: string, project?: string) => apiFetchForServer<{ results: DreamUndoResult[] }>(server,
  `/api/dream/runs/${encodeURIComponent(runId)}/undo${project ? `?project=${encodeURIComponent(project)}` : ''}`, { method: 'POST' });
export const putDreamProject = (server: Server, id: string, patch: DreamProjectPatch) => apiFetchForServer<{ ok: true }>(server, `/api/dream/project?id=${encodeURIComponent(id)}`, json('PUT', patch));
// Teto de ids por pedido que o servidor aceita na rota em lote.
const DREAM_PROJECTS_BATCH = 1000;
// `applied` no erro = quantos o servidor já tinha gravado antes dele.
const withApplied = (e: unknown, applied: number) => Object.assign(e instanceof Error ? e : new Error(String(e)), { applied });
/** Mesma mudança em vários projetos, em lotes de até 1000; `changed` = quantos mudaram de fato. Servidor antigo, sem a
 *  rota em lote: um pedido por projeto, em sequência, e `changed` conta os gravados. Falha no meio lança o erro
 *  com `applied`, porque parte já pode estar gravada. */
export async function putDreamProjects(server: Server, ids: string[], patch: DreamProjectsPatch): Promise<{ ok: true; changed: number }> {
  let changed = 0;
  for (let at = 0; at < ids.length; at += DREAM_PROJECTS_BATCH) {
    try {
      const reply = await apiFetchForServer<{ ok: true; changed: number }>(server, '/api/dream/projects',
        json('PUT', { ids: ids.slice(at, at + DREAM_PROJECTS_BATCH), ...patch }));
      changed += reply.changed;
    } catch (e) {
      // Só o primeiro lote revela servidor sem a rota; depois dele a rota existe.
      if (at > 0 || !isMissingRoute(e)) throw withApplied(e, changed);
      return putOneByOne(server, ids, patch);
    }
  }
  return { ok: true, changed };
}
async function putOneByOne(server: Server, ids: string[], patch: DreamProjectsPatch): Promise<{ ok: true; changed: number }> {
  let changed = 0;
  for (const id of ids) {
    try { await putDreamProject(server, id, patch); } catch (e) { throw withApplied(e, changed); }
    changed += 1;
  }
  return { ok: true, changed };
}
export const dismissDreamSuggestion = (server: Server, index: number) => apiFetchForServer<{ ok: true }>(server, '/api/dream/suggestions/dismiss', json('POST', { index }));
export const stopDream = (server: Server) => apiFetchForServer<{ stopping: true }>(server, '/api/dream/stop', { method: 'POST' });
const callsPath = (runId: string, project: string, n?: number) =>
  `/api/dream/runs/${encodeURIComponent(runId)}/calls${n === undefined ? '' : `/${n}`}?project=${encodeURIComponent(project)}`;
/** `unread`: quantas chamadas o servidor não conseguiu ler; servidor antigo não manda. */
export const getDreamCalls = (server: Server, runId: string, project: string) =>
  apiFetchForServer<{ calls: DreamCallMeta[]; unread?: number }>(server, callsPath(runId, project));
export const getDreamCall = (server: Server, runId: string, project: string, n: number) =>
  apiFetchForServer<DreamCall>(server, callsPath(runId, project, n));

/** Andamento ao vivo da máquina que sonha: um `progress` na abertura e a cada mudança (`null` = parada). */
export function openDreamEvents(server: Server, onProgress: (progress: DreamProgress | null) => void): EventSourceLike {
  const origin = apiEnv().origin;
  const base = baseOf(server);
  const sameOrigin = !!origin && (!base || base === origin);
  const url = `${base}/api/dream/events${sameOrigin ? '' : `?token=${encodeURIComponent(server.token)}`}`;
  const source = apiEnv().createEventSource(url, { withCredentials: sameOrigin });
  // O servidor manda `ping` a cada 10 s; ouvir o evento é o que rearma o vigia de silêncio do app durante
  // uma chamada longa do modelo, sem mudança de andamento.
  source.addEventListener('ping', () => {});
  source.addEventListener('progress', (ev) => {
    // `null` quer dizer "acabou"; só dado vazio ou torto é ignorado.
    if (!ev.data) return;
    let next: DreamProgress | null;
    try { next = JSON.parse(ev.data) as DreamProgress | null; } catch { return; }
    onProgress(next);
  });
  return source;
}

export type DreamCallLabel =
  | { kind: 'conversation'; n: number; part: number | null }
  | { kind: 'notes'; machine: string }
  | { kind: 'organizer' } | { kind: 'user' } | { kind: 'other'; label: string };
/**
 * Nome da entrada que o servidor dá a cada analisador: `s{sessão}-p{parte}.txt` ou `memory-{máquina}-{n}.txt`.
 * `parts` = quantas partes cada sessão tem na lista; a parte só aparece quando a sessão tem mais de uma.
 */
export function dreamCallLabel(label: string, parts: Record<number, number> = {}): DreamCallLabel {
  if (label === 'organizer') return { kind: 'organizer' };
  if (label === 'user') return { kind: 'user' };
  const s = /^s(\d+)-p(\d+)\.txt$/.exec(label);
  if (s) { const n = Number(s[1]); return { kind: 'conversation', n: n + 1, part: (parts[n] ?? 1) > 1 ? Number(s[2]) + 1 : null }; }
  const notes = /^memory-(.+)-\d+\.txt$/.exec(label);
  return notes ? { kind: 'notes', machine: notes[1] } : { kind: 'other', label };
}
/** Partes por sessão, contadas nos rótulos da lista de chamadas. */
export function dreamCallParts(labels: string[]): Record<number, number> {
  const out: Record<number, number> = {};
  for (const l of labels) { const s = /^s(\d+)-p\d+\.txt$/.exec(l); if (s) out[Number(s[1])] = (out[Number(s[1])] ?? 0) + 1; }
  return out;
}
export function dreamCallTitle(label: DreamCallLabel, labelOf: (machine: string) => string = (x) => x): string {
  switch (label.kind) {
    case 'conversation': return label.part ? m.dream_call_conversation_part({ n: label.n, part: label.part }) : m.dream_call_conversation({ n: label.n });
    case 'notes': return m.dream_call_notes_from({ machine: labelOf(label.machine) });
    case 'organizer': return m.dream_call_organizer();
    case 'user': return m.dream_progress_user();
    default: return label.label;
  }
}

/** Início da rodada no horário local, `dd/MM HH:mm`, tirado do `run_id` (`YYYYMMDD-HHMMSS-xxxx`, em UTC). */
export function dreamRunWhen(runId: string): string {
  const p = /^(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})(\d{2})/.exec(runId);
  if (!p) return runId;
  const at = new Date(Date.UTC(+p[1], +p[2] - 1, +p[3], +p[4], +p[5], +p[6]));
  const two = (n: number) => String(n).padStart(2, '0');
  return `${two(at.getDate())}/${two(at.getMonth() + 1)} ${two(at.getHours())}:${two(at.getMinutes())}`;
}

/** `claude-haiku-5-5` → `Haiku`. */
export const dreamModelName = (model: string) => {
  const family = /^claude-([a-z]+)/.exec(model)?.[1];
  return family ? family[0].toUpperCase() + family.slice(1) : model;
};

/** Duração curta (`8 s`, `11 min`, `1 h 05 min`) para o andamento. */
export function dreamSpan(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return `${s} s`;
  const min = Math.floor(s / 60);
  if (min < 60) return `${min} min`;
  return `${Math.floor(min / 60)} h ${String(min % 60).padStart(2, '0')} min`;
}
export const dreamSince = (iso: string, now = Date.now()) => dreamSpan(now - Date.parse(iso));

/** O que mudou nas notas de um projeto, numa frase curta. */
export function dreamNotesText(notes: DreamProjectProgress['notes']): string {
  if (!notes) return '';
  const parts = [
    notes.new ? m.dream_notes_new({ n: notes.new }) : '',
    notes.changed ? m.dream_notes_changed({ n: notes.changed }) : '',
    notes.removed ? m.dream_notes_removed({ n: notes.removed }) : '',
  ].filter(Boolean);
  return parts.length ? parts.join(', ') : m.dream_notes_none();
}
const isActive = (s: DreamProjectStage) => s === 'reading' || s === 'analyzing' || s === 'organizing' || s === 'writing';
/** Projetos que contam na rodada (o pulado por falta de conversa nova sai do "N de M"). */
const counted = (p: DreamProgress) => p.projects.filter((x) => x.status !== 'skipped');
/** Bloco enquanto sonha: em que projeto está (`n` de `total`), o nome dele (`null` entre um e outro) e o que está fazendo. */
export function dreamProgressLines(p: DreamProgress): { n: number; total: number; project: string | null; detail: string; fraction: number } {
  const list = counted(p);
  const current = p.current === null ? null : p.projects[p.current] ?? null;
  const at = current ? list.indexOf(current) : -1;
  const done = list.filter((x) => !isActive(x.status) && x.status !== 'queued').length;
  const total = Math.max(list.length, 1);
  const name = current ? (current.id === DREAM_USER_PROJECT ? m.dream_progress_user() : current.name) : '';
  const detail = !current ? ''
    : current.status === 'reading' ? m.dream_progress_reading({ project: name })
    : current.status === 'organizing' ? m.dream_progress_organizing({ project: name })
    : current.status === 'writing' ? m.dream_progress_writing({ project: name })
    : m.dream_progress_analyzing({ project: name, done: Math.min(current.calls_done + 1, Math.max(current.calls_total - 1, 1)), total: Math.max(current.calls_total - 1, 1) });
  // Barra: projetos acabados mais a fração das chamadas do atual.
  const share = current && current.calls_total ? current.calls_done / current.calls_total : 0;
  return {
    n: at < 0 ? Math.min(done + 1, total) : at + 1,
    total,
    project: current && name,
    detail,
    fraction: list.length ? Math.min(1, (done + (current && isActive(current.status) ? share : 0)) / list.length) : 0,
  };
}
/** Linha de estado de um projeto na lista, enquanto a rodada está no ar; `null` = não está na rodada. */
export function dreamRowState(p: DreamProgress | null | undefined, id: string): { text: string; tone: 'muted' | 'active' | 'error' } | null {
  const row = p?.projects.find((x) => x.id === id);
  if (!row) return null;
  switch (row.status) {
    case 'queued': return { text: m.dream_row_queued(), tone: 'muted' };
    case 'reading': case 'organizing': case 'writing': case 'analyzing': {
      const total = Math.max(row.calls_total - 1, 1);
      return { text: m.dream_row_running({ done: Math.min(row.calls_done + 1, total), total }), tone: 'active' };
    }
    case 'done': return { text: m.dream_row_done({ notes: dreamNotesText(row.notes), cost: dreamUsd(row.cost_usd) }), tone: 'muted' };
    case 'failed': case 'stopped': return row.error ? { text: dreamErrorText(row.error), tone: 'error' } : null;
    default: return null;
  }
}

// Mapa explícito: acesso dinâmico a `m` perde o tipo gerado pelo Paraglide.
const KNOWN: Record<string, (detail: string) => string> = {
  dream_running: () => m.dream_error_dream_running(),
  dream_not_dreamer: () => m.dream_error_dream_not_dreamer(),
  dream_no_budget: () => m.dream_error_dream_no_budget(),
  dream_project_cap: () => m.dream_error_dream_project_cap(),
  dream_memory_changed: (detail) => m.dream_error_dream_memory_changed({ detail }),
  dream_rejected: () => m.dream_error_dream_rejected(),
  dream_no_credit: () => m.dream_error_dream_no_credit(),
  dream_account_limited: () => m.dream_error_dream_account_limited(),
  dream_not_logged_in: () => m.dream_error_dream_not_logged_in(),
  dream_peer_failed: (detail) => m.dream_error_dream_peer_failed({ detail }),
  dream_stopped: () => m.dream_error_dream_stopped(),
  dream_timeout: () => m.dream_error_dream_timeout(),
  dream_budget_exhausted: () => m.dream_error_dream_budget_exhausted(),
  dream_locked: (detail) => m.dream_error_dream_locked({ detail }),
  dream_interrupted: () => m.dream_error_dream_interrupted(),
  dream_record_unreadable: () => m.dream_error_dream_record_unreadable(),
  dream_note_unreadable: () => m.dream_error_dream_note_unreadable(),
  dream_project_gone: () => m.dream_error_dream_project_gone(),
  dream_memory_unreadable: () => m.dream_error_dream_memory_unreadable(),
  dream_steps_unreadable: () => m.dream_error_dream_steps_unreadable(),
};

/** Marca do servidor (`MEMORY_AI_MARK`) antes do motivo da IA da Memória, que falhou antes do pagador do sonho. */
const MEMORY_AI_MARK = 'memory_ai:';

const MEMORY_AI: Record<string, () => string> = {
  provider: () => m.dream_memory_ai_provider(),
  cut: () => m.dream_memory_ai_cut(),
  refused: () => m.dream_memory_ai_refused(),
};

/** Texto de um `last_error` ou mensagem do servidor no formato `código: detalhe`. */
export function dreamErrorText(raw: string): string {
  const at = raw.indexOf(MEMORY_AI_MARK);
  const why = at < 0 ? '' : raw.slice(at + MEMORY_AI_MARK.length).trim();
  // Servidor anterior manda a frase pronta em vez do código.
  const memoryAi = MEMORY_AI[why]?.() ?? why;
  const own = at < 0 ? raw : raw.slice(0, at).replace(/[\s:;]+$/, '');
  const i = own.indexOf(':');
  const code = (i < 0 ? own : own.slice(0, i)).trim();
  const detail = i < 0 ? '' : own.slice(i + 1).trim();
  const text = KNOWN[code]?.(detail) ?? m.dream_error_generic({ detail: own });
  // A frase da recusa não diz o que recusou, e nenhuma fala da IA da Memória.
  const reasons = [code === 'dream_rejected' ? detail : '', memoryAi].filter(Boolean);
  return reasons.length ? `${text} (${reasons.join('; ')})` : text;
}

/** Falta a contagem de algum projeto ligado: o servidor responde antes de ela acabar, e o número só chega numa releitura. */
export const dreamUncounted = (status: DreamStatus): boolean =>
  status.projects.some((p) => p.enabled && (p.new_sessions === null || !!p.count_error));

/** Texto do erro lançado por uma chamada do sonho (`apiFetchForServer`). */
export function dreamFailure(error: unknown): string {
  const e = (error ?? {}) as { code?: string; message?: string; envelope?: { msg?: unknown; params?: { field?: unknown } } };
  if (e.code === 'dream_invalid_config') {
    const field = e.envelope?.params?.field;
    return field === 'hour' ? m.dream_invalid_hour() : field === 'project_folders' ? m.dream_folders_invalid() : m.dream_invalid_cap();
  }
  // O servidor manda `código: detalhe` no msg; sem ele, o código sozinho.
  if (e.code?.startsWith('dream_')) return dreamErrorText(typeof e.envelope?.msg === 'string' ? e.envelope.msg : e.code);
  return m.dream_error_generic({ detail: e.message || String(error) });
}

/** Uma linha por lugar que não voltou: o motivo do servidor quando ele manda, senão a frase antiga. */
export const dreamUndoFailures = (results: DreamUndoResult[], labelOf: (machine: string) => string) =>
  results.filter((r) => !r.ok).map((r) =>
    r.error ? `${labelOf(r.machine)}: ${dreamErrorText(r.error)}` : m.dream_undo_failed({ machine: labelOf(r.machine) }));

/** Uma máquina da pessoa e o que ela disse: `config` da última leitura boa, `error` da última que falhou, até responder de novo. */
export interface DreamMachine {
  id: string; label: string;
  /** Id do servidor que o app já conhecia, para dizer o nome da que ainda não respondeu. */
  machineId?: string;
  config?: DreamConfig; error?: string;
  /** Sendo relida: a `config` é a de antes. */
  pending?: boolean;
  /** Projetos ligados nela, contados só para desempatar, e por que a contagem falhou. */
  projectsOn?: number; countError?: string;
}
/** `tied`: falta contar os projetos ligados delas. `unset`: todas responderam e nenhuma sonha. `missing`: a que sonha não
 *  respondeu; `machine` `null` = nem se sabe qual é. */
export type DreamerPick = { kind: 'waiting' } | { kind: 'tied'; ids: string[] } | { kind: 'found'; id: string } | { kind: 'unset' }
  | { kind: 'missing'; machine: string | null };

const machineIdOf = (x: DreamMachine) => x.config?.this_machine || x.machineId || null;
const isDown = (x: DreamMachine) => x.error !== undefined;
/** O que ela respondeu agora: a configuração guardada de quem caiu, ou está sendo relida, não prova nada. */
const freshConfig = (x: DreamMachine) => (isDown(x) || x.pending ? undefined : x.config);
/** É a única condição, além de ligado, para o servidor dela sonhar. */
const pointsToItself = (c?: DreamConfig): c is DreamConfig => !!c?.machine && c.machine === c.this_machine;

/** Olha a configuração de todas as máquinas, nunca só a da ativa: a que estava desligada quando a escolha foi gravada volta
 *  com um valor velho. Sonha a que respondeu agora e aponta para si; entre várias, a mais apontada, depois a ligada, depois a
 *  que tem mais projetos ligados e, por fim, a ordem do id. Se quem respondeu aponta mais para uma que não respondeu, é ela
 *  que falta. `held` é o id da que valia antes desta leitura. O app do computador segue a mesma regra (`pick_dreamer`). */
export function pickDreamer(machines: readonly DreamMachine[], held: string | null = null): DreamerPick {
  const configs = machines.flatMap((x) => freshConfig(x) ?? []);
  const votes = (machine: string) => configs.filter((c) => c.machine === machine).length;
  const own = machines.flatMap((x) => {
    const c = freshConfig(x);
    return pointsToItself(c) ? [{ id: x.id, machine: c.machine, votes: votes(c.machine), enabled: c.enabled, projectsOn: x.projectsOn }] : [];
  });
  const best = own.length ? own.reduce((a, b) => (b.votes > a.votes || (b.votes === a.votes && b.enabled && !a.enabled) ? b : a)) : null;
  // Com mais da metade das que podem responder apontando para ela, nenhuma resposta que falta muda a escolha.
  // Com respostas ainda por chegar, outra só toma o lugar da que valia com a maioria.
  const able = machines.filter((x) => !isDown(x) || x.pending).length;
  const early = (machine: string | null, count: number) => machines.some((x) => x.pending) && machine !== held && count * 2 <= able;
  const reachable = machines.filter((x) => !isDown(x));
  if (reachable.some((x) => !freshConfig(x)) && (!best || best.votes * 2 <= reachable.length)) return { kind: 'waiting' };
  // Apontada e sem resposta: caiu, está desligada no app ou não está nele.
  const absent = [...new Set(configs.map((c) => c.machine))].filter((id) => id && !configs.some((c) => c.this_machine === id))
    .sort((a, b) => votes(b) - votes(a) || (a < b ? -1 : 1))[0] ?? null;
  if (!best) {
    // Ninguém aponta para ela, mas da última vez era ela que sonhava.
    const said = (id: string) => machines.filter((x) => x.config?.machine === id).length;
    const last = machines.flatMap((x) => (isDown(x) && pointsToItself(x.config) ? [x.config.machine] : []))
      .sort((a, b) => Number(b === held) - Number(a === held) || said(b) - said(a) || (a < b ? -1 : 1))[0] ?? null;
    const machine = absent ?? (machines.every(isDown) ? held : null) ?? last;
    if (held !== null && early(machine, machine === null ? 0 : votes(machine))) return { kind: 'waiting' };
    return machine !== null || machines.some(isDown) ? { kind: 'missing', machine } : { kind: 'unset' };
  }
  if (absent !== null && votes(absent) > best.votes) {
    return held !== null && early(absent, votes(absent)) ? { kind: 'waiting' } : { kind: 'missing', machine: absent };
  }
  const tied = own.filter((x) => x.votes === best.votes && x.enabled === best.enabled);
  if (tied.length > 1 && tied.some((x) => x.projectsOn === undefined)) return { kind: 'tied', ids: tied.map((x) => x.id) };
  tied.sort((a, b) => (b.projectsOn ?? 0) - (a.projectsOn ?? 0) || (a.machine < b.machine ? -1 : 1));
  if (early(tied[0].machine, best.votes)) return { kind: 'waiting' };
  return { kind: 'found', id: tied[0].id };
}

/** Qual é a máquina que sonha e por que não há nada dela para mostrar. `off`: as desligadas neste app, fora da escolha. */
export function dreamerMissingText(machine: string | null, machines: readonly DreamMachine[], off: readonly DreamMachine[] = []): string {
  const reasons = (list: DreamMachine[]) => list.map((x) => `${x.label}: ${x.error ?? ''}`).join('; ');
  const down = machines.filter(isDown);
  if (machine === null) {
    return machines.length === 1 ? `${m.dream_load_error()} · ${down[0]?.error ?? ''}` : m.dream_machine_unknown({ error: reasons(down) });
  }
  const known = machines.find((x) => machineIdOf(x) === machine);
  if (known) return m.dream_machine_missing({ machine: known.label, error: known.error ?? '' });
  const disabled = off.find((x) => machineIdOf(x) === machine);
  if (disabled) return m.dream_machine_disabled({ machine: disabled.label });
  // Sem o id de alguma, ela pode ser a que sonha: não dá para dizer que não está neste app.
  const maybe = [...down.filter((x) => !machineIdOf(x)), ...off.filter((x) => !machineIdOf(x)).map((x) => ({ ...x, error: m.dream_machine_off_here() }))];
  return maybe.length ? m.dream_machine_missing({ machine, error: reasons(maybe) }) : m.dream_machine_not_here({ machine });
}

export type DreamFileChange = { file: string; kind: 'added' | 'removed' | 'changed' | 'archived' };
/** Só os arquivos que mudaram, em ordem de nome. */
export function dreamFileChanges(before: Record<string, string>, after: Record<string, string>, retired: string[] = []): DreamFileChange[] {
  const files = [...new Set([...Object.keys(before), ...Object.keys(after)])].sort();
  const out: DreamFileChange[] = [];
  for (const file of files) {
    if (!(file in before)) out.push({ file, kind: 'added' });
    else if (!(file in after)) out.push({ file, kind: 'removed' });
    else if (before[file] !== after[file]) out.push({ file, kind: retired.includes(file) ? 'archived' : 'changed' });
  }
  return out;
}

const DROPPED_MAX = 8;
/** As recusas da rodada num projeto, uma por linha; acima do limite, "e mais N". Sem recusa: vazio. */
export function dreamDroppedText(dropped: string[] = []): string {
  const rest = dropped.length - DROPPED_MAX;
  return [...dropped.slice(0, DROPPED_MAX), ...(rest > 0 ? [m.atualizar_e_mais({ n: rest })] : [])].join('\n');
}
/** Rodada que só teve recusas não gravou nada: não há o que desfazer. */
export const dreamOnlyDropped = (projects: DreamRunProject[]) =>
  projects.some((p) => p.dropped?.length) && !projects.some((p) => p.places.some((place) => place.written));
/** O registro da noite não abriu: a data e o custo que vêm no lugar não são os dela. */
export const dreamRecordUnreadable = (project: DreamRunProject) => project.places.some((place) => place.error === 'dream_record_unreadable');
/** Nenhum lugar mostrado tem o que desfazer. O registro ilegível só conta com a memória privada ligada (`private_memory` do
 *  status): sem ela, o Desfazer da noite ainda devolve a memória global. Modo desconhecido: quem responde é o servidor. */
export const dreamNothingToUndo = (projects: DreamRunProject[], privateMemory?: boolean) => {
  const places = projects.flatMap((p) => p.places);
  return !!places.length && places.every((place) => place.error === 'dream_project_gone' || (!!privateMemory && place.error === 'dream_record_unreadable'));
};

export const dreamUsd = (value: number) => value.toFixed(2);
/** Máquinas e conversas novas do projeto; contagem desconhecida não aparece. */
export const dreamFactsText = (machines: string, newSessions: number | null, projectId = '') =>
  [machines, newSessions === null ? '' : projectId.startsWith('memory:')
    ? m.memory_beta_new_items({ n: newSessions }) : m.dream_new_sessions({ n: newSessions })].filter(Boolean).join(' · ');
export const dreamLastText = (at: string | null, cost: number) =>
  at ? m.dream_last({ when: fmtWhen(Date.parse(at) / 1000), cost: dreamUsd(cost) }) : m.dream_never();

/** "próximo sonho hoje às 03:00" ou, passado o horário, "amanhã". Hora inválida: vazio. */
export function dreamNextText(hour: string, now = new Date()): string {
  if (!validDreamHour(hour)) return '';
  const [h, min] = hour.split(':').map(Number);
  const today = h * 60 + min > now.getHours() * 60 + now.getMinutes();
  // "à 01:00", "às 03:00": o português pede o singular para uma hora.
  if (h === 1) return today ? m.memory_page_next_dream_today_one({ time: hour }) : m.memory_page_next_dream_tomorrow_one({ time: hour });
  return today ? m.memory_page_next_dream_today({ time: hour }) : m.memory_page_next_dream_tomorrow({ time: hour });
}
export const validDreamHour = (hour: string) => /^([01]\d|2[0-3]):[0-5]\d$/.test(hour);
/** `null` = campo vazio; `undefined` = inválido. Aceita vírgula decimal do teclado brasileiro. */
export function parseDreamCap(text: string): number | null | undefined {
  const t = text.trim();
  if (!t) return null;
  const value = Number(t.replace(',', '.'));
  return Number.isFinite(value) && value > 0 ? value : undefined;
}

export type DreamDiffLine = { kind: ' ' | '-' | '+'; text: string };
/** Antes e depois de um arquivo, linha a linha. */
// shortcut: tabela LCS O(n·m), cabe nas notas de memória (centenas de linhas); trocar por Myers se vierem arquivos grandes.
export function dreamLineDiff(before: string, after: string): DreamDiffLine[] {
  const a = before ? before.split('\n') : [];
  const b = after ? after.split('\n') : [];
  const t = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) t[i][j] = a[i] === b[j] ? t[i + 1][j + 1] + 1 : Math.max(t[i + 1][j], t[i][j + 1]);
  const out: DreamDiffLine[] = [];
  let i = 0, j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) { out.push({ kind: ' ', text: a[i] }); i++; j++; }
    else if (t[i + 1][j] >= t[i][j + 1]) out.push({ kind: '-', text: a[i++] });
    else out.push({ kind: '+', text: b[j++] });
  }
  while (i < a.length) out.push({ kind: '-', text: a[i++] });
  while (j < b.length) out.push({ kind: '+', text: b[j++] });
  return out;
}
