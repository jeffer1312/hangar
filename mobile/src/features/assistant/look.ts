import { useMemo } from 'react';
import { create } from 'zustand';
import {
  defaultLookChange, errorText, getAssistantLook, parseAssistantLookView, patchAssistantLook, restoreAssistantLook, undoAssistantLook,
  type AssistantLook, type AssistantLookChange, type AssistantLookView, type Server,
} from '@hangar/core';
import { haptic } from '../../ui/haptics';
import { prefs } from '../../stores/prefs';
import { errorCode } from './model';

/** O que a mudança escolhe; `all`: a aparência inteira. Duas do mesmo campo: vale a mais nova. */
type LookField = 'character' | 'accent' | 'personality' | 'all' | 'file' | `on:${string}` | `place:${string}`;
type Change = (look: AssistantLook) => AssistantLookChange;
/** Uma mudança na fila, guardada como intenção ("desligar X", "X no lugar 2"), nunca como a lista de peças pronta: a lista desfaria o que outro
 * aparelho mudou. `apply` já a mostra, `send` a calcula e grava sobre a aparência que está no servidor. `undoable`: a tela oferece o Desfazer dela.
 * `once`: não se repete sobre outra aparência, nem no "Tentar de novo". `known`: o que a pessoa viu naquele campo, ou mandou daqui; outro valor ali é
 * escolha de outro aparelho. */
interface LookJob {
  field: LookField; change?: Change; known?: Set<string>;
  apply: (look: AssistantLook) => AssistantLook; send: (server: Server, view: AssistantLookView) => Promise<AssistantLookView>; undoable?: boolean; once?: boolean;
}
/** `jobs`: o que ainda não gravou, na ordem dos toques. `failed`: o motivo e o que não gravou; sem nada, foi a leitura. `undo`: a mudança que o
 * Desfazer da tela volta. `current`: `view` veio da máquina; do disco, ou de antes de uma falha, ela se mostra mas não serve de base para gravar.
 * `unconfirmed`: por campo, o que foi enviado sem resposta e pode estar na máquina, até ela ser lida. */
interface LookEntry {
  view: AssistantLookView | null; jobs: readonly LookJob[]; failed: { text: string; jobs: readonly LookJob[] } | null; undo?: string | null; current?: boolean;
  unconfirmed?: Readonly<Record<string, string>>;
}
const EMPTY: LookEntry = { view: null, jobs: [], failed: null };

// Em disco: com a máquina do Assistente fora do ar, o app reaberto ainda mostra a última aparência conhecida.
const KEY = 'assistant.look.v1';
function stored(): { owner: string | null; byServer: Record<string, LookEntry> } {
  try {
    const raw = JSON.parse(prefs.getString(KEY) ?? '{}') as { owner?: unknown; views?: Record<string, unknown> };
    return {
      owner: typeof raw.owner === 'string' ? raw.owner : null,
      byServer: Object.fromEntries(Object.entries(raw.views ?? {}).flatMap(([id, value]) => {
        const view = parseAssistantLookView(value);
        return view ? [[id, { ...EMPTY, view }] as const] : [];
      })),
    };
  } catch { return { owner: null, byServer: {} }; }
}

/** A aparência lida de cada servidor e o que falta gravar. `owner`: a última máquina em que o Assistente respondeu. */
export const useAssistantLook = create<{ owner: string | null; byServer: Record<string, LookEntry> }>(() => stored());
useAssistantLook.subscribe((s, before) => {
  const views = (state: typeof s) => Object.fromEntries(Object.entries(state.byServer).flatMap(([id, e]) => (e.view ? [[id, e.view] as const] : [])));
  if (s.owner === before.owner && Object.keys({ ...s.byServer, ...before.byServer }).every((id) => s.byServer[id]?.view === before.byServer[id]?.view)) return;
  // Sem ir ao disco a tela segue igual; só o app reaberto sem rede não teria o que mostrar.
  try { prefs.set(KEY, JSON.stringify({ owner: s.owner, views: views(s) })); } catch { /* a próxima leitura tenta de novo */ }
});

const entryOf = (serverId: string) => useAssistantLook.getState().byServer[serverId] ?? EMPTY;
const put = (serverId: string, next: (entry: LookEntry) => Partial<LookEntry>) => useAssistantLook.setState((s) => {
  const entry = s.byServer[serverId] ?? EMPTY;
  return { byServer: { ...s.byServer, [serverId]: { ...entry, ...next(entry) } } };
});
const without = (jobs: readonly LookJob[], job: LookJob) => jobs.filter((x) => x !== job);

const pieceIn = (field: LookField) => field.slice(field.indexOf(':') + 1);
/** O valor do campo, para comparar. O do lugar é a ordem inteira, com as desligadas: desligar uma peça não a muda. */
function valueOf(field: LookField, look: AssistantLook): string {
  if (field === 'character' || field === 'accent' || field === 'personality') return look[field];
  if (field.startsWith('on:')) return String(look.pieces.find((p) => p.id === pieceIn(field))?.on);
  if (field.startsWith('place:')) return JSON.stringify(look.pieces.map((p) => p.id));
  return JSON.stringify([look.character, look.accent, look.surface, look.background, look.personality, look.pieces]);
}
const fieldsOf = (look: AssistantLook): LookField[] =>
  ['character', 'accent', 'personality', 'all', ...look.pieces.flatMap((p): LookField[] => [`on:${p.id}`, `place:${p.id}`])];
/** Quantas peças seguem na mesma ordem entre si: o tamanho da maior sequência comum às duas listas. */
function keptInOrder(before: readonly string[], after: readonly string[]): number {
  const runs: number[] = [];
  for (const id of after) {
    const at = before.indexOf(id);
    runs.push(at < 0 ? 0 : 1 + Math.max(0, ...runs.filter((_, i) => before.indexOf(after[i]) < at)));
  }
  return Math.max(0, ...runs);
}
/** A própria peça mudou de lugar: sem ela, a sequência que ficou em ordem não encurta. O índice mudaria também com a mudança de outra. */
function pieceMoved(id: string, before: readonly string[], after: readonly string[]): boolean {
  const others = (order: readonly string[]) => order.filter((x) => x !== id);
  return keptInOrder(others(before), others(after)) === keptInOrder(before, after);
}
/** Outro aparelho escolheu, no mesmo campo, algo que a pessoa não viu nem pediu: a mudança daqui caiu. */
function fell({ field, known, apply }: LookJob, look: AssistantLook): boolean {
  const there = valueOf(field, look);
  if (!known?.size || known.has(there) || there === valueOf(field, apply(look))) return false;
  if (!field.startsWith('place:')) return true;
  const order = look.pieces.map((p) => p.id);
  return [...known].every((seen) => pieceMoved(pieceIn(field), JSON.parse(seen) as string[], order));
}
/** A aparência lida da máquina, sem as mudanças que ela derrubou; o aviso sai com a última que não gravou. */
function taken(entry: LookEntry, view: AssistantLookView) {
  const stands = (jobs: readonly LookJob[]) => jobs.filter((job) => !fell(job, view.look));
  const left = stands(entry.failed?.jobs ?? []);
  return { view, current: true, unconfirmed: undefined, jobs: stands(entry.jobs), failed: entry.failed?.jobs.length ? (left.length ? { ...entry.failed, jobs: left } : null) : entry.failed };
}

/** `look` saiu daqui: nas mudanças que ainda não gravaram, não conta como escolha de outro aparelho. */
function learn(serverId: string, look: AssistantLook): void {
  const { jobs, failed } = entryOf(serverId);
  for (const job of [...jobs, ...(failed?.jobs ?? [])]) job.known?.add(valueOf(job.field, look));
}
/** O envio que falhou pode ter gravado. As mudanças que ainda vêm também precisam saber, mesmo depois de ele sair de `failed`. */
function keepUnconfirmed(serverId: string, look: AssistantLook): void {
  learn(serverId, look);
  put(serverId, () => ({ unconfirmed: Object.fromEntries(fieldsOf(look).map((field) => [field, valueOf(field, look)])) }));
}

const changeJob = (field: LookField, change: Change, undoable?: boolean, known = new Set<string>()): LookJob => ({
  field, change, undoable, known, apply: (look) => ({ ...look, ...change(look) }), send: (to, view) => patchAssistantLook(to, view.rev, change(view.look)),
});
/** O que o "Tentar de novo" ainda deve de `job` depois de `later`: nada, se ela escolheu o mesmo. O "Voltar ao padrão" e a mudança de lugar se
 * refazem com ela por cima, para não desfazer o que a pessoa escolheu depois. */
function owedAfter(job: LookJob, later: LookJob): LookJob | null {
  if (later.field === 'all' || later.field === job.field) return null;
  const { change } = job;
  const { change: next } = later;
  const under = job.field === 'all' || (job.field.startsWith('place:') && later.field.startsWith('place:'));
  return under && change && next ? changeJob(job.field, (look) => {
    const first = change(look);
    return { ...first, ...next({ ...look, ...first }) };
  }, job.undoable, job.known) : job;
}
const owedJobs = (jobs: readonly LookJob[], later: readonly LookJob[]): readonly LookJob[] =>
  jobs.flatMap((job) => later.reduce<LookJob | null>((left, next) => left && owedAfter(left, next), job) ?? []);
/** A falha depois de outra mudança; sem nada a refazer, ela acabou. */
function failedAfter(failed: LookEntry['failed'], later: LookJob): LookEntry['failed'] {
  if (!failed?.jobs.length) return failed;
  const jobs = owedJobs(failed.jobs, [later]);
  return jobs.length ? { ...failed, jobs } : null;
}

// Um pedido por vez em cada servidor: toques seguidos gravam na ordem, e a leitura não traz o arquivo de antes de um deles.
const lines = new Map<string, Promise<void>>();
// Sobe na remoção da máquina: a resposta que chega depois não a traz de volta, nem para outra que entrou com o mesmo id.
const removals = new Map<string, number>();
export function inLine(serverId: string, run: (live: () => boolean) => Promise<void>): void {
  const before = removals.get(serverId);
  const live = () => removals.get(serverId) === before;
  lines.set(serverId, (lines.get(serverId) ?? Promise.resolve()).then(() => (live() ? run(live) : undefined)));
}

const reading = new Set<string>();
/** Relê a aparência; a que já espera a vez serve para todos os pedidos. */
export function readAssistantLook(server: Server): void {
  if (reading.has(server.id)) return;
  reading.add(server.id);
  inLine(server.id, async (live) => {
    reading.delete(server.id);
    try {
      const view = await getAssistantLook(server);
      if (!live()) return;
      put(server.id, (e) => { const next = taken(e, view); return { ...next, failed: next.failed?.jobs.length ? next.failed : null }; });
      useAssistantLook.setState({ owner: server.id });
    } catch (e) { if (live()) put(server.id, (entry) => ({ failed: { text: errorText(e), jobs: entry.failed?.jobs ?? [] } })); }
  });
}

function enqueue(server: Server, job: LookJob): void {
  const { view: seen, failed, jobs, unconfirmed } = entryOf(server.id);
  if (unconfirmed && job.field in unconfirmed) job.known?.add(unconfirmed[job.field]);
  // O que ainda não gravou também conta: um pedido sem resposta pode ter chegado à máquina.
  let look = seen?.look;
  if (look) job.known?.add(valueOf(job.field, look));
  for (const x of [...(failed?.jobs ?? []), ...jobs]) if (look) { look = x.apply(look); job.known?.add(valueOf(job.field, look)); }
  // Mexer de novo depois de uma falha já é a resposta a ela; na mesma leva, o que falhou continua à vista.
  put(server.id, (e) => ({ jobs: [...e.jobs, job], failed: e.jobs.length ? failedAfter(e.failed, job) : null }));
  inLine(server.id, async (live) => {
    const dropped = () => !entryOf(server.id).jobs.includes(job);
    const send = async (on: AssistantLookView) => {
      try { return await job.send(server, on); }
      catch (e) {
        if (live() && errorCode(e) !== 'look_changed') keepUnconfirmed(server.id, job.apply(on.look));
        throw e;
      }
    };
    try {
      if (dropped()) return;
      const entry = entryOf(server.id);
      let view = entry.current && entry.view ? entry.view : await getAssistantLook(server);
      if (!live()) return;
      const base = view;
      put(server.id, (e) => taken(e, base));
      if (dropped()) return;
      let saved: AssistantLookView;
      try { saved = await send(view); }
      catch (e) {
        // Outro aparelho, ou um editor, mudou antes: a mesma mudança vai sobre o que está lá agora.
        if (errorCode(e) !== 'look_changed') throw e;
        const fresh = view = await getAssistantLook(server);
        if (!live()) return;
        put(server.id, (now) => taken(now, fresh));
        if (job.once) throw e;
        if (dropped()) return;
        saved = await send(fresh);
      }
      if (!live()) return;
      // Sem mudar nada o servidor não guarda retrato: o `undo` dele seria o de uma mudança anterior.
      const undo = job.undoable && saved.rev !== view.rev ? saved.undo : null;
      put(server.id, (e) => ({ view: saved, jobs: without(e.jobs, job), undo }));
      learn(server.id, saved.look);
    } catch (e) {
      if (!live()) return;
      const rest = without(entryOf(server.id).jobs, job);
      const owed = owedJobs([job], rest);
      put(server.id, () => ({ current: false, jobs: rest }));
      // A que já foi trocada por outra na fila não falhou para a pessoa.
      if (!owed.length) return;
      haptic.error();
      put(server.id, (entry) => ({ failed: { text: errorText(e), jobs: [...(entry.failed?.jobs ?? []), ...(job.once ? [] : owed)] } }));
    }
  });
}

/** Muda a aparência: vale na tela no toque e grava na ordem. `change` parte da aparência da hora de gravar. */
export const changeAssistantLook = (server: Server, field: LookField, change: Change) => enqueue(server, changeJob(field, change));
/** "Usar o último que funcionou". */
export const fixAssistantLook = (server: Server) => enqueue(server, { field: 'file', apply: (look) => look, send: (to, view) => restoreAssistantLook(to, view.rev) });
/** "Voltar ao padrão". */
export const resetAssistantLook = (server: Server) => enqueue(server, changeJob('all', defaultLookChange, true));
/** O Desfazer dele. */
export const undoLookReset = (server: Server, id: string) => enqueue(server, { field: 'all', once: true, apply: (look) => look, send: (to) => undoAssistantLook(to, id) });
/** O Desfazer da resposta que mudou a aparência. A recusa volta a quem pediu: não é uma mudança daqui que ficou por gravar. */
export const undoLookChange = (server: Server, id: string) => new Promise<void>((resolve, reject) => inLine(server.id, async (live) => {
  try {
    const view = await undoAssistantLook(server, id);
    if (live()) { put(server.id, () => ({ view, current: true, undo: null })); learn(server.id, view.look); }
    resolve();
  } catch (e) {
    // Recusado ou sem resposta, a aparência daqui pode não ser mais a da máquina.
    if (live()) { put(server.id, () => ({ current: false })); readAssistantLook(server); }
    reject(e);
  }
}));
/** "Tentar de novo": relê ou refaz, na ordem, o que não gravou. */
export function retryAssistantLook(server: Server): void {
  const jobs = entryOf(server.id).failed?.jobs ?? [];
  put(server.id, () => ({ failed: null }));
  if (jobs.length) jobs.forEach((job) => enqueue(server, job)); else readAssistantLook(server);
}

/** `undo`: o que o Desfazer volta; `null` quando não há, ou algo mudou depois. */
export interface ShownLook { look: AssistantLook | null; view: AssistantLookView | null; error: string; undo: string | null }
/** A aparência na tela: a lida com as mudanças que ainda estão gravando. */
export function useShownLook(serverId: string | null): ShownLook {
  const entry = useAssistantLook((s) => (serverId ? s.byServer[serverId] : undefined)) ?? EMPTY;
  const look = useMemo(() => entry.view && entry.jobs.reduce((l, job) => job.apply(l), entry.view.look), [entry.view, entry.jobs]);
  const undo = !entry.jobs.length && entry.undo && entry.undo === entry.view?.undo ? entry.undo : null;
  return { look, view: entry.view, error: entry.failed?.text ?? '', undo };
}

/** Esquece a aparência das máquinas removidas, na memória e no disco. */
export function forgetAssistantLooks(ids: readonly string[]): void {
  for (const id of ids) { removals.set(id, (removals.get(id) ?? 0) + 1); reading.delete(id); lines.delete(id); }
  useAssistantLook.setState((s) => ({
    owner: s.owner && ids.includes(s.owner) ? null : s.owner,
    byServer: Object.fromEntries(Object.entries(s.byServer).filter(([id]) => !ids.includes(id))),
  }));
}
/** O que veio do disco pode ser de máquina removida com o Assistente fechado: só ficam as de `ids`. */
export function keepAssistantLooks(ids: readonly string[]): void {
  const gone = Object.keys(useAssistantLook.getState().byServer).filter((id) => !ids.includes(id));
  if (gone.length) forgetAssistantLooks(gone);
}
