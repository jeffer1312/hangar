import { useMemo } from 'react';
import { create } from 'zustand';
import {
  applyAssistantDrawing, defaultLookChange, deleteAssistantImage, errorText, getAssistantLook, parseAssistantLookView, patchAssistantLook, restoreAssistantLook, undoAssistantLook,
  type AssistantLook, type AssistantLookChange, type AssistantLookView, type Server,
} from '@hangar/core';
import { haptic } from '../../ui/haptics';
import { prefs } from '../../stores/prefs';
import { errorCode, errorStatus } from './model';

/** O que a mudança escolhe; `all`: a aparência inteira. Duas do mesmo campo: vale a mais nova. */
type LookField = 'character' | 'accent' | 'personality' | 'all' | 'file' | 'own' | `on:${string}` | `place:${string}`;
type Change = (look: AssistantLook) => AssistantLookChange;
/** Uma mudança na fila, guardada como intenção: a lista de peças pronta desfaria o que outro aparelho mudou.
 * `known`: o que a pessoa viu ou mandou naquele campo; outro valor ali é escolha de outro aparelho. */
interface LookJob {
  field: LookField; change?: Change; known?: Set<string>;
  /** As que vieram depois e se refazem por cima desta. */
  later?: readonly LookJob[];
  /** O `undo` da máquina antes do envio sem resposta: outro no lugar diz que ele gravou. */
  undoBefore?: string | null;
  apply: (look: AssistantLook) => AssistantLook; send: (server: Server, view: AssistantLookView) => Promise<AssistantLookView>; undoable?: boolean; once?: boolean;
  /** Quem pediu recebe o resultado, e a falha é dele: não vira mudança por gravar. */
  done?: { saved: () => void; failed: (e: unknown) => void };
}
/** `jobs`: o que ainda não gravou, na ordem dos toques. `failed`: o motivo e o que não gravou; sem nada, foi a leitura. `undo`: a mudança que o
 * Desfazer da tela volta, e `undoOf`, o campo dela. `current`: `view` veio da máquina; do disco, ou de antes de uma falha, ela se mostra mas não serve de base para gravar.
 * `unconfirmed`: por campo, o que foi enviado sem resposta e pode estar na máquina, até ela ser lida. `unsure`: idem, sem saber o que ficou lá. */
interface LookEntry {
  view: AssistantLookView | null; jobs: readonly LookJob[]; failed: { text: string; jobs: readonly LookJob[] } | null; undo?: string | null; undoOf?: LookField; current?: boolean;
  unconfirmed?: Readonly<Record<string, string>>; unsure?: boolean;
  /** A versão da máquina, que diz quais peças ela enche. */
  api?: number;
}
const EMPTY: LookEntry = { view: null, jobs: [], failed: null };

// Em disco: com a máquina do Assistente fora do ar, o app reaberto ainda mostra a última aparência conhecida.
const KEY = 'assistant.look.v1';
function stored(): { owner: string | null; byServer: Record<string, LookEntry> } {
  try {
    const raw = JSON.parse(prefs.getString(KEY) ?? '{}') as { owner?: unknown; views?: Record<string, unknown>; apis?: Record<string, unknown> };
    return {
      owner: typeof raw.owner === 'string' ? raw.owner : null,
      byServer: Object.fromEntries(Object.entries(raw.views ?? {}).flatMap(([id, value]) => {
        const view = parseAssistantLookView(value);
        const api = raw.apis?.[id];
        return view ? [[id, { ...EMPTY, view, ...(typeof api === 'number' ? { api } : {}) }] as const] : [];
      })),
    };
  } catch { return { owner: null, byServer: {} }; }
}

/** A aparência lida de cada servidor e o que falta gravar. `owner`: a última máquina em que o Assistente respondeu. */
export const useAssistantLook = create<{ owner: string | null; byServer: Record<string, LookEntry> }>(() => stored());
useAssistantLook.subscribe((s, before) => {
  const views = (state: typeof s) => Object.fromEntries(Object.entries(state.byServer).flatMap(([id, e]) => (e.view ? [[id, e.view] as const] : [])));
  const apis = (state: typeof s) => Object.fromEntries(Object.entries(state.byServer).flatMap(([id, e]) => (e.view && e.api !== undefined ? [[id, e.api] as const] : [])));
  const same = (id: string) => s.byServer[id]?.view === before.byServer[id]?.view && s.byServer[id]?.api === before.byServer[id]?.api;
  if (s.owner === before.owner && Object.keys({ ...s.byServer, ...before.byServer }).every(same)) return;
  // Sem ir ao disco a tela segue igual; só o app reaberto sem rede não teria o que mostrar.
  try { prefs.set(KEY, JSON.stringify({ owner: s.owner, views: views(s), apis: apis(s) })); } catch { /* a próxima leitura tenta de novo */ }
});

const entryOf = (serverId: string) => useAssistantLook.getState().byServer[serverId] ?? EMPTY;
const put = (serverId: string, next: (entry: LookEntry) => Partial<LookEntry>) => useAssistantLook.setState((s) => {
  const entry = s.byServer[serverId] ?? EMPTY;
  return { byServer: { ...s.byServer, [serverId]: { ...entry, ...next(entry) } } };
});
const apiOf = (serverId: string) => entryOf(serverId).api ?? 0;
/** A última versão que a máquina disse; 0 enquanto não disse nenhuma. */
export const useLookApi = (serverId: string) => useAssistantLook((s) => s.byServer[serverId]?.api ?? 0);
export function keepLookApi(serverId: string, api: number): void {
  if (entryOf(serverId).api !== api) put(serverId, () => ({ api }));
}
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
const withLater = (jobs: readonly LookJob[]) => jobs.flatMap((job) => [job, ...(job.later ?? [])]);
/** A aparência lida da máquina, sem as mudanças que ela derrubou; o aviso sai com a última que não gravou. */
function taken(entry: LookEntry, view: AssistantLookView) {
  const all = withLater([...entry.jobs, ...(entry.failed?.jobs ?? [])]);
  // O que está lá pode ser nosso: na dúvida, fica a escolha mais nova da pessoa.
  if (entry.unsure) for (const job of all) job.known?.add(valueOf(job.field, view.look));
  for (const job of all) if (job.later) job.later = job.later.filter((x) => !fell(x, view.look));
  const stands = (jobs: readonly LookJob[]) => jobs.filter((job) => !fell(job, view.look));
  const left = stands(entry.failed?.jobs ?? []);
  return { view, current: true, unconfirmed: undefined, unsure: false, jobs: stands(entry.jobs), failed: entry.failed?.jobs.length ? (left.length ? { ...entry.failed, jobs: left } : null) : entry.failed };
}

/** `look` saiu daqui: nas mudanças que ainda não gravaram, não conta como escolha de outro aparelho. */
function learn(serverId: string, look: AssistantLook): void {
  const { jobs, failed } = entryOf(serverId);
  for (const job of withLater([...jobs, ...(failed?.jobs ?? [])])) job.known?.add(valueOf(job.field, look));
}
/** O envio que falhou pode ter gravado. As mudanças que ainda vêm também precisam saber, mesmo depois de ele sair de `failed`. */
function keepUnconfirmed(serverId: string, look: AssistantLook): void {
  learn(serverId, look);
  put(serverId, () => ({ unconfirmed: Object.fromEntries(fieldsOf(look).map((field) => [field, valueOf(field, look)])) }));
}

function changeJob(field: LookField, change: Change, from: Pick<LookJob, 'undoable' | 'known' | 'later'> = {}): LookJob {
  const whole: Change = (look) => (job.later ?? []).reduce<AssistantLookChange>((sum, x) => ({ ...sum, ...x.change?.({ ...look, ...sum }) }), change(look));
  const job: LookJob = {
    known: new Set(), ...from, field, change, apply: (look) => ({ ...look, ...whole(look) }), send: (to, view) => patchAssistantLook(to, view.rev, whole(view.look)),
  };
  return job;
}
/** O que o "Tentar de novo" ainda deve de `job` depois de `later`: nada, se ela escolheu o mesmo. O "Voltar ao padrão" e a mudança de lugar se
 * refazem com ela por cima, para não desfazer o que a pessoa escolheu depois. */
function owedAfter(job: LookJob, later: LookJob): LookJob | null {
  if (later.field === 'all' || later.field === job.field) return null;
  const under = job.field === 'all' || (job.field.startsWith('place:') && later.field.startsWith('place:'));
  return under && job.change && later.change
    ? changeJob(job.field, job.change, { undoable: job.undoable, known: job.known, later: [...(job.later ?? []), later, ...(later.later ?? [])] }) : job;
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

const reading = new Map<string, boolean>();
/** Relê a aparência; a que já espera a vez serve para todos os pedidos. A falha só se mostra com `asked`, pela pessoa, ou sem nada na tela: a da
 * releitura automática já fica no diário do `apiFetch`. */
export function readAssistantLook(server: Server, asked = false): void {
  const queued = reading.get(server.id);
  reading.set(server.id, asked || !!queued);
  if (queued !== undefined) return;
  inLine(server.id, async (live) => {
    const tell = reading.get(server.id);
    reading.delete(server.id);
    try {
      const view = await getAssistantLook(server);
      if (!live()) return;
      put(server.id, (e) => { const next = taken(e, view); return { ...next, failed: next.failed?.jobs.length ? next.failed : null }; });
      useAssistantLook.setState({ owner: server.id });
    } catch (e) { if (live() && (tell || !entryOf(server.id).view)) put(server.id, (entry) => ({ failed: { text: errorText(e), jobs: entry.failed?.jobs ?? [] } })); }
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
        if (live() && errorCode(e) !== 'look_changed') {
          if (job.undoBefore === undefined) job.undoBefore = on.undo;
          // O Desfazer não diz daqui o que deixou lá.
          if (job.change) keepUnconfirmed(server.id, job.apply(on.look)); else put(server.id, () => ({ unsure: true }));
        }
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
      const savedBefore = job.undoBefore !== undefined && saved.undo !== job.undoBefore;
      const undo = job.undoable && (saved.rev !== view.rev || savedBefore) ? saved.undo : null;
      put(server.id, (e) => ({ view: saved, jobs: without(e.jobs, job), undo, undoOf: job.field }));
      // Gravada, vale só o que ela deixou: uma ordem que nunca chegou lá esconderia a escolha de outro aparelho.
      job.known?.clear();
      learn(server.id, saved.look);
      job.done?.saved();
    } catch (e) {
      if (!live()) return;
      const rest = without(entryOf(server.id).jobs, job);
      const owed = owedJobs([job], rest);
      put(server.id, () => ({ current: false, jobs: rest }));
      // Sem resposta pode ter gravado: relê, e quem pediu decide se repete.
      if (job.done) { readAssistantLook(server); job.done.failed(e); return; }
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
export const resetAssistantLook = (server: Server) => enqueue(server, changeJob('all', (look) => defaultLookChange(look, apiOf(server.id)), { undoable: true }));
/** Põe em uso uma imagem da pessoa que já está na máquina. */
export const wearOwnCharacter = (server: Server, file: string) => enqueue(server, changeJob('character', () => ({ character: `own:${file}` }), { undoable: true }));
/** Põe em uso o desenho pronto. Recusado, ele continua pronto, e o motivo volta a quem pediu. */
export const wearDrawing = (server: Server, id: string) => new Promise<void>((saved, failed) => enqueue(server, {
  field: 'character', undoable: true, apply: (look) => look, done: { saved: () => saved(), failed },
  send: (to, view) => applyAssistantDrawing(to, id, view.rev).catch((e: unknown) => {
    // Sem resposta, ele pode já estar em uso: só a repetição traz o Desfazer dessa troca.
    if (errorStatus(e)) throw e;
    return applyAssistantDrawing(to, id, view.rev, true);
  }),
}));
/** Apaga um personagem da pessoa; em uso, volta ao orbe. */
export const deleteOwnCharacter = (server: Server, file: string) => enqueue(server, {
  field: 'own', once: true, apply: (look) => (look.character === `own:${file}` ? { ...look, character: 'orb' } : look), send: (to) => deleteAssistantImage(to, file),
});
/** O Desfazer do "Voltar ao padrão" e da troca para um personagem da pessoa. */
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
  if (jobs.length) jobs.forEach((job) => enqueue(server, job)); else readAssistantLook(server, true);
}

/** `undo`: o que o Desfazer volta; `null` quando não há, ou algo mudou depois. `undoCharacter`: ele volta só o personagem. */
export interface ShownLook { look: AssistantLook | null; view: AssistantLookView | null; error: string; undo: string | null; undoCharacter: boolean }
/** A aparência na tela: a lida com as mudanças que ainda estão gravando. */
export function useShownLook(serverId: string | null): ShownLook {
  const entry = useAssistantLook((s) => (serverId ? s.byServer[serverId] : undefined)) ?? EMPTY;
  const look = useMemo(() => entry.view && entry.jobs.reduce((l, job) => job.apply(l), entry.view.look), [entry.view, entry.jobs]);
  const undo = !entry.jobs.length && entry.undo && entry.undo === entry.view?.undo ? entry.undo : null;
  return { look, view: entry.view, error: entry.failed?.text ?? '', undo, undoCharacter: entry.undoOf === 'character' };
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
