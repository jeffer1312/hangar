// Modo noite em todas as máquinas próprias. O resultado fica aqui, e não na tela: falha ao ligar numa máquina ou ao
// autorizar um item continua à vista depois de sair e voltar.
import { create } from 'zustand';
import { actOnNight, errorClass, getNight, getNightReports, isMissingRoute, nightEnd, newNightId, ownUpdatableServers, registrarDiag, startNight, stopNight,
  type NightAction, type NightJoined, type NightReport, type NightStart, type NightView, type Server } from '@hangar/core';
import { errorText } from '../../net/errorText';
import { useServers } from '../../stores/servers';
import { errorStatus } from '../assistant/model';
import { nextSkew, nightOn, nightReleases, nightRowKey, nightRows, nightStarts, nightStops, nightTonight, type NightEdits, type NightMachine } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

export interface NightFailure { serverId: string; error: string }
export type NightActState = { state: 'sending' } | { state: 'done' } | { state: 'failed'; error: string };
export interface NightState {
  machines: NightMachine[];
  /** O que a pessoa marcou e nenhuma máquina confirmou ainda. */
  edits: NightEdits;
  /** A chave "Liberar merge de todas" mexida aqui; `null` vale o que a noite em curso diz. */
  mergeAll: boolean | null;
  /** Minuto do dia escolhido para terminar; `null` vale o padrão, ou a hora da noite em curso. */
  endMinute: number | null;
  busy: 'start' | 'stop' | 'update' | null;
  failures: NightFailure[];
  /** Desligado aqui: o relatório abre quando ficar pronto, sem esperar a pessoa sair e voltar ao app. */
  awaitingReport: boolean;
  /** A folha está na pilha: o relatório toma o lugar dela. */
  sheetOpen: boolean;
  reports: Record<string, NightReport[]>;
  reportsState: 'idle' | 'loading' | 'ready';
  reportFailures: NightFailure[];
  acts: Record<string, NightActState>;
}

const empty = (): NightState => ({ machines: [], edits: {}, mergeAll: null, endMinute: null, busy: null, failures: [], awaitingReport: false, sheetOpen: false,
  reports: {}, reportsState: 'idle', reportFailures: [], acts: {} });
export const useNight = create<NightState>(empty);
const { getState: get, setState: set } = useNight;

const own = () => ownUpdatableServers(useServers.getState().servers);
const serverOf = (id: string) => own().find((server) => server.id === id);

export const nightErrorText = (error: unknown) => errorText(error).trim() || m.erro_desconhecido();

const patchMachine = (next: NightMachine) => set((state) => ({ machines: state.machines.map((item) => (item.serverId === next.serverId ? next : item)) }));
const before = (id: string) => get().machines.find((item) => item.serverId === id) ?? null;

function answered(id: string, view: NightView) {
  const old = before(id);
  patchMachine({ serverId: id, status: 'ok', view, error: null, skew: nextSkew(old?.view ? old.skew : null, view, Date.now()) });
}
function refused(id: string, error: unknown) {
  const old = before(id);
  const kind = isMissingRoute(error) ? 'old' : typeof errorStatus(error) === 'number' ? 'failed' : 'offline';
  patchMachine({ serverId: id, status: kind, view: kind === 'old' ? null : old?.view ?? null, error: nightErrorText(error), skew: old?.skew ?? 0 });
}

// Leitura que começou antes de ligar, mudar ou desligar traz o estado de antes: não grava.
let writes = 0;
let reading: Promise<void> | null = null;

/** Relê todas as máquinas próprias; cada uma aparece quando responde, sem esperar a que está fora do ar. `fresh` não
 *  aproveita a leitura em curso: a que ficou aberta quando o app foi para o fundo volta como falha de rede. */
export function refreshNight(fresh = false): Promise<void> {
  if (reading && !fresh) return reading;
  if (fresh) writes++;
  const mine = read().finally(() => { if (reading === mine) reading = null; });
  reading = mine;
  return mine;
}
/** Ligada por outro aparelho: o que foi marcado aqui era de uma noite que não começou. */
function wasRead(id: string, view: NightView) {
  const off = !nightTonight(get().machines, Date.now());
  answered(id, view);
  if (off && view.on) set({ endMinute: null, edits: {}, mergeAll: null });
}
async function read() {
  const servers = own();
  const known = get().machines;
  if (servers.length !== known.length || servers.some((server, i) => known[i].serverId !== server.id)) {
    set({ machines: servers.map((server) => known.find((item) => item.serverId === server.id)
      ?? { serverId: server.id, status: 'reading', view: null, error: null, skew: 0 }) });
  }
  const at = writes;
  await Promise.all(servers.map((server) => getNight(server).then(
    (view) => { if (at === writes) wasRead(server.id, view); },
    (error: unknown) => { if (at === writes) refused(server.id, error); })));
}

/** Uma gravação em várias máquinas, com as leituras do meio descartadas. */
async function writing<T>(run: () => Promise<T>): Promise<T> {
  writes++;
  try { return await run(); } finally { writes++; }
}

async function send(serverId: string, start: NightStart, failures: NightFailure[]): Promise<boolean> {
  const server = serverOf(serverId);
  if (!server) return false;
  try {
    answered(serverId, await startNight(server, start));
    return true;
  } catch (error) {
    // A recusa (409 da noite anterior ainda fechando, hora inválida) não tira a máquina da lista.
    if (isMissingRoute(error) || typeof errorStatus(error) !== 'number') refused(serverId, error);
    failures.push({ serverId, error: isMissingRoute(error) ? m.night_machine_outdated() : nightErrorText(error) });
    return false;
  }
}

/** A resposta pode ter se perdido com o modo já ligado lá: outra dona do aviso do fim mandaria um segundo. */
async function isLit(serverId: string, id: string): Promise<boolean> {
  const server = serverOf(serverId);
  if (!server) return false;
  try {
    const view = await getNight(server);
    if (!view.on || view.id !== id) return false;
    answered(serverId, view);
    return true;
  } catch { return false; }
}

/** `wanted`: a chave de todas mexida aqui; `null` deixa cada máquina com a que tem.
 *  Manda a mesma noite a `machines`; exatamente uma, a primeira que aceita, fica com o aviso do fim. */
async function sendAll(machines: readonly NightMachine[], id: string, endsAt: number, edits: NightEdits, wanted: boolean | null): Promise<{ on: string[]; failures: NightFailure[] }> {
  const failures: NightFailure[] = [];
  const rest = nightStarts(machines, edits, id, endsAt, wanted);
  const on: string[] = [];
  // Na que já estava nesta noite, ligada não prova que o pedido chegou.
  const already = machines.filter((machine) => machine.view?.on && machine.view.id === id).map((machine) => machine.serverId);
  while (rest.length && !on.length) {
    const { serverId, start } = rest.shift()!;
    if (await send(serverId, { ...start, notify: true }, failures) || (!already.includes(serverId) && await isLit(serverId, id))) on.push(serverId);
  }
  await Promise.all(rest.map(async ({ serverId, start }) => { if (await send(serverId, start, failures)) on.push(serverId); }));
  return { on, failures };
}

const withoutServers = (edits: NightEdits, ids: readonly string[]): NightEdits =>
  Object.fromEntries(Object.entries(edits).filter(([key]) => !ids.includes(key.split('\n')[0])));

/** Liga em todas as máquinas que respondem. Devolve se ao menos uma ligou; as que falharam ficam em `failures`. */
export async function turnOnNight(endsAt: number): Promise<boolean> {
  if (get().busy) return false;
  set({ busy: 'start', failures: [] });
  try {
    const { on, failures } = await writing(() => sendAll(get().machines, newNightId(), endsAt, get().edits, get().mergeAll));
    set((state) => ({ failures, edits: withoutServers(state.edits, on), mergeAll: on.length ? null : state.mergeAll, endMinute: on.length ? null : state.endMinute, awaitingReport: false }));
    return on.length > 0;
  } finally { set({ busy: null }); }
}

let updateWanted = false;
let updating: Promise<void> = Promise.resolve();
/** Manda o que mudou à noite em curso; mudança feita durante o envio sai logo depois, num envio só. */
export function updateNight(): Promise<void> {
  updateWanted = true;
  if (!get().busy) updating = sendUpdates();
  return updating;
}
async function sendUpdates() {
  set({ busy: 'update', failures: [] });
  try {
    // Desligar no meio troca o `busy`, e o que faltava mandar não vai mais.
    while (updateWanted && get().busy === 'update') {
      updateWanted = false;
      const night = nightTonight(get().machines, Date.now());
      if (!night?.id || night.endsAt === null) break;
      const { id } = night;
      const { edits, endMinute, mergeAll } = get();
      const endsAt = endMinute === null ? night.endsAt : nightEnd(new Date(), endMinute).getTime() / 1000;
      // A máquina que saiu da noite, ou nunca entrou, não liga por causa de um ajuste nas outras.
      const lit = get().machines.filter((machine) => nightOn(machine, Date.now()));
      const { failures } = await writing(() => sendAll(lit, id, endsAt, edits, mergeAll));
      // A hora ou a chave nova não chegou à que está na noite sem responder.
      if (endMinute !== null || mergeAll !== null) failures.push(...lit.filter((machine) => machine.status !== 'ok').map(({ serverId, error }) => ({ serverId, error: error ?? m.erro_desconhecido() })));
      // Aceita ou recusada, a tela volta a mostrar o que as máquinas dizem; o que mudou no meio segue para a próxima volta.
      set((state) => ({ failures, endMinute: state.endMinute === endMinute ? null : state.endMinute,
        mergeAll: state.mergeAll === mergeAll ? null : state.mergeAll,
        edits: Object.fromEntries(Object.entries(state.edits).filter(([key, edit]) => edits[key] !== edit)) }));
    }
  } finally { set((state) => ({ busy: state.busy === 'update' ? null : state.busy })); }
}

/** Desliga onde está ligado. Devolve se alguma desligou. */
export async function turnOffNight(): Promise<boolean> {
  const { busy } = get();
  if (busy === 'start' || busy === 'stop') return false;
  set({ busy: 'stop', failures: [] });
  try {
    // A mudança que chegasse à máquina depois do desligar ligaria a noite de novo.
    await updating;
    const failures: NightFailure[] = [];
    const targets = nightStops(get().machines, Date.now());
    const stopped = await writing(() => Promise.all(targets.map(async ({ serverId }) => {
      const server = serverOf(serverId);
      if (!server) return false;
      try { answered(serverId, await stopNight(server)); return true; }
      catch (error) { failures.push({ serverId, error: nightErrorText(error) }); return false; }
    })));
    const any = stopped.some(Boolean);
    set({ failures, edits: {}, mergeAll: null, endMinute: null, awaitingReport: any });
    return any;
  } finally { set({ busy: null }); }
}

/** Libera o merge de todas; ao desligar, volta a escolha de cada uma. */
export function setNightMergeAll(on: boolean) {
  set({ mergeAll: on });
  if (nightTonight(get().machines, Date.now())) void updateNight();
}

/** Marca uma sessão; com o modo ligado, vale na hora. */
export function editNightSession(serverId: string, name: string, change: { included?: boolean; canMerge?: boolean }) {
  const key = nightRowKey(serverId, name);
  // Tirar uma de "todas" deixa as outras liberadas, agora uma a uma.
  const { machines, mergeAll } = get();
  const edits = { ...get().edits };
  const released = machines.filter((machine) => nightReleases(machine, mergeAll));
  const splits = change.canMerge === false && released.some((machine) => machine.serverId === serverId);
  for (const machine of splits ? released : []) {
    for (const row of nightRows(machine, edits, true)) {
      const at = nightRowKey(machine.serverId, row.name);
      if (row.canMerge) edits[at] = { ...edits[at], canMerge: true };
    }
  }
  edits[key] = { ...edits[key], ...change };
  set({ edits, mergeAll: splits ? false : mergeAll });
  if (nightTonight(get().machines, Date.now())) void updateNight();
}
export const pickNightEnd = (endMinute: number) => set({ endMinute });

/** Os relatórios de todas as máquinas; a que não respondeu diz por quê e as outras aparecem. */
export async function loadNightReports(): Promise<void> {
  set({ reportsState: 'loading' });
  const failures: NightFailure[] = [];
  const reports: Record<string, NightReport[]> = {};
  await Promise.all(own().map(async (server) => {
    try { reports[server.id] = await getNightReports(server); }
    catch (error) {
      if (isMissingRoute(error)) return;
      failures.push({ serverId: server.id, error: nightErrorText(error) });
      const kept = get().reports[server.id];
      if (kept) reports[server.id] = kept;
    }
  }));
  set({ reports, reportFailures: failures, reportsState: 'ready' });
}

const isReport = (value: unknown): value is NightReport => !!value && typeof value === 'object' && Array.isArray((value as NightReport).waiting);
function keepReport(serverId: string, report: NightReport) {
  set((state) => ({ reports: { ...state.reports, [serverId]: (state.reports[serverId] ?? []).map((item) => (item.id === report.id ? report : item)) } }));
}

/** Com a noite na chave: cada relatório numera os itens do começo. */
export const nightActKey = (serverId: string, night: string, item: string) => `${serverId}\n${night}\n${item}`;
/** Autoriza ou troca, na máquina dona do item. */
export async function actNight(serverId: string, action: Exclude<NightAction, { action: 'seen' }>): Promise<boolean> {
  const key = nightActKey(serverId, action.id, action.item);
  const mark = (state: NightActState) => set((all) => ({ acts: { ...all.acts, [key]: state } }));
  if (get().acts[key]?.state === 'sending') return false;
  const server = serverOf(serverId);
  if (!server) { mark({ state: 'failed', error: m.chat_servidor_removido() }); return false; }
  mark({ state: 'sending' });
  try {
    const answer = await actOnNight(server, action);
    if (isReport(answer)) keepReport(serverId, answer);
    mark({ state: 'done' });
    return true;
  } catch (error) {
    mark({ state: 'failed', error: nightErrorText(error) });
    return false;
  }
}

/** Marca a noite como vista em todas as máquinas dela. */
export async function seeNight(night: NightJoined): Promise<void> {
  await Promise.all(night.serverIds.map(async (id) => {
    const server: Server | undefined = serverOf(id);
    if (!server) return;
    try {
      const report = await actOnNight(server, { action: 'seen', id: night.id });
      if (isReport(report)) keepReport(id, report);
    } catch (error) {
      // Só faz o relatório abrir de novo na próxima volta.
      registrarDiag({ evento: 'night.seen_failed', nivel: 'aviso', codigo: 'night_seen_failed', classe: errorClass(error) }, server.baseUrl);
    }
  }));
}

export function _resetNightForTests() { writes = 0; reading = null; updateWanted = false; updating = Promise.resolve(); set(empty(), true); }
