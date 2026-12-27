import { useEffect } from 'react';
import { create } from 'zustand';
import {
  acknowledgeConflicts, chooseMain, currentMainChoice, leaveDifferences, mainChoiceToRemember, mainMachineDifferences, mainMachineFailures, mainMachineGate, mainMachineSync,
  MAIN_MACHINE_STEPS, ownUpdatableServers, parseMainChoice, readMainMachine, registrarDiag, settleMainMachine, syncDifferences, type DifferenceOption, type DifferenceSync, type MachineFailure, type MainChoice,
  type MainMachineConflict, type MainMachineDifference, type MainMachineProgress, type MainMachineRead, type MainMachineReads, type MainMachineStepState,
  type MainMachineSteps, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { prefs } from '../../stores/prefs';
import { useServers } from '../../stores/servers';

/** O toque numa diferença: fica aqui para o andamento e o resultado continuarem depois de sair da página. */
export interface DifferenceTap {
  difference: MainMachineDifference;
  at: number;
  /** A última leitura em que a máquina dele ainda enviava alguma coisa: o prazo conta daqui. */
  active?: number;
  /** O pedido ainda não voltou. */
  pending: boolean;
  /** "Deixar como está". */
  leave: boolean;
  /** Que opção foi mandada; vazio em "Deixar como está". */
  option: DifferenceOption | null;
  /** Quem recusou o pedido. */
  failed: readonly MachineFailure[];
}

interface MainMachineState {
  reads: MainMachineReads;
  /** A última escolha que este app viu: sem ela a pergunta volta quando só responde quem ainda não a recebeu. */
  remembered: MainChoice | null;
  /** Da última gravação da escolha. */
  failed: readonly MachineFailure[];
  asking: boolean;
  /** A primeira conferência terminou: o tour espera por ela para não ser cortado pela pergunta. */
  checked: boolean;
  /** Ficou sem resposta porque ninguém podia ser escolhido: volta quando alguma puder. */
  pending: boolean;
  /** A pessoa seguiu depois de falhar ao gravar: só pergunta de novo na próxima abertura. */
  skipped: boolean;
  saving: boolean;
  /** A escolha feita no detalhe de uma máquina (`page`) não gravou. */
  saveFailed: { page: string; list: readonly MachineFailure[] } | null;
  taps: Readonly<Record<string, DifferenceTap>>;
  seenFailed: readonly MachineFailure[];
}

const CHOICE_KEY = 'mainMachine.choice';
function savedChoice(): MainChoice | null {
  try { return parseMainChoice(JSON.parse(prefs.getString(CHOICE_KEY) ?? 'null')); } catch { return null; }
}

const EMPTY: Omit<MainMachineState, 'remembered'> = { reads: {}, failed: [], asking: false, checked: false, pending: false, skipped: false, saving: false, saveFailed: null, taps: {}, seenFailed: [] };
export const useMainMachine = create<MainMachineState>(() => ({ ...EMPTY, remembered: savedChoice() }));
const get = useMainMachine.getState;
const set = useMainMachine.setState;
const servers = () => useServers.getState().servers;
const machinesKey = (list: readonly Server[]) => ownUpdatableServers(list).map((s) => `${s.id}@${s.baseUrl}`).join('|');

// ---- Leitura ----

const choiceOf = (read: MainMachineRead | undefined): MainChoice | null => (read?.state === 'ok' ? read.view.choice : null);

/** `steady`: uma falta de resposta no meio do envio não vira "desligada". */
function put(id: string, next: MainMachineRead, steady = false): void {
  const was = get().remembered;
  set((state) => {
    const before = state.reads[id];
    // Leitura pedida antes de uma gravação chega depois dela com a escolha velha.
    const known = choiceOf(before);
    const stale = next.state === 'ok' && !!known && (next.view.choice?.stamp ?? 0) < known.stamp;
    if (stale || (steady && next.state === 'offline' && before?.state === 'ok')) return state;
    const reads = { ...state.reads, [id]: next };
    const remembered = mainChoiceToRemember(servers(), reads, state.remembered);
    // Toda leitura traz a escolha num objeto novo: só a que mudou conta, em disco e na tela.
    return { reads, taps: stillMoving(withoutOutdated(state.taps, reads), id, next), remembered: JSON.stringify(remembered) === JSON.stringify(state.remembered) ? state.remembered : remembered };
  });
  const { remembered } = get();
  if (remembered !== was) prefs.set(CHOICE_KEY, JSON.stringify(remembered));
}

async function readOne(server: Server, steady = false): Promise<void> {
  put(server.id, await readMainMachine(server), steady);
}

/** Junta só o que a chamada trouxe: o que não mudou pode ter sido relido no meio. */
function absorb(next: MainMachineReads, before: MainMachineReads): void {
  for (const [id, read] of Object.entries(next)) if (read !== before[id]) put(id, read);
}

/** Uma leitura mostrou máquina ligada sem a escolha: entrega já, e só insiste depois disto, para quem recusa não virar laço. */
const SETTLE_EVERY_MS = 300_000;
let nudgedAt = 0;

function missesChoice(id: string): boolean {
  const { reads, remembered, asking, saving } = get();
  const read = reads[id];
  // Com a pergunta na tela ou gravando, a entrega já está em curso.
  if (asking || saving || read?.state !== 'ok') return false;
  const choice = currentMainChoice(servers(), reads, remembered);
  return !!choice && (read.view.choice?.stamp !== choice.stamp || read.view.choice?.origin !== choice.origin);
}

/** Relê cada máquina no próprio ritmo: a que demora não segura as outras. */
function follow(ms: number, steady: boolean): () => void {
  const list = ownUpdatableServers(servers());
  if (list.length < 2) return () => {};
  let stopped = false;
  const timers = new Map<string, ReturnType<typeof setTimeout>>();
  const loop = async (id: string) => {
    const server = servers().find((s) => s.id === id);
    if (!server) return;
    await readOne(server, steady);
    if (missesChoice(id) && Date.now() - nudgedAt >= SETTLE_EVERY_MS) { nudgedAt = Date.now(); void settle(); }
    if (!stopped) timers.set(id, setTimeout(() => { void loop(id); }, ms));
  };
  for (const server of list) void loop(server.id);
  return () => { stopped = true; timers.forEach((timer) => clearTimeout(timer)); };
}

export function useMainMachineFollow(active: boolean, ms: number, steady = false): void {
  const key = useServers((s) => machinesKey(s.servers));
  useEffect(() => (active ? follow(ms, steady) : undefined), [active, ms, steady, key]);
}

// ---- A pergunta ----

/** Quanto a que demora ainda pode trazer a escolha, contado da última resposta das outras. */
const ASK_AFTER_MS = 3_000;

let answered: (() => void) | null = null;
let running: Promise<void> | null = null;

/** Lê as máquinas e, sem escolha em nenhuma, abre a pergunta; resolve quando não há mais o que perguntar. Quem chegou depois da
 *  escolha a recebe sem pergunta. Ao abrir o app e quando a lista de máquinas muda. */
export function askMainMachine(): Promise<void> {
  running ??= ask().finally(() => {
    running = null;
    set({ checked: true, pending: !get().skipped && ownUpdatableServers(servers()).length > 1 && !hasChoice() });
  });
  return running;
}

const hasChoice = () => currentMainChoice(servers(), get().reads, get().remembered) !== null;

/** Na volta do fundo e quando alguma volta a poder ser escolhida: sem escolha à vista, confere de novo; com ela, entrega a quem ficou
 *  sem, sem segurar o que vem depois. */
export function retryMainMachine(): Promise<void> {
  if (running) return running;
  if (hasChoice()) { void Promise.all(ownUpdatableServers(servers()).map((server) => readOne(server))).then(settle); return Promise.resolve(); }
  return get().skipped ? Promise.resolve() : askMainMachine();
}

async function ask(): Promise<void> {
  for (;;) {
    const key = machinesKey(servers());
    const list = ownUpdatableServers(servers());
    if (list.length < 2) return;
    let decide = () => {};
    const early = new Promise<void>((resolve) => { decide = resolve; });
    // Quem ainda não respondeu conta como desligada.
    const silent: MainMachineReads = Object.fromEntries(list.map((server) => [server.id, { state: 'offline' as const }]));
    const askable = () => mainMachineGate(servers(), { ...silent, ...get().reads }, get().remembered).ask;
    let wait: ReturnType<typeof setTimeout> | undefined;
    // Com a escolha já vista numa, ou com as outras já lidas sem nenhuma, a máquina desligada não segura a abertura.
    const all = Promise.all(list.map(async (server) => {
      await readOne(server);
      clearTimeout(wait);
      if (hasChoice()) decide(); else if (askable()) wait = setTimeout(decide, ASK_AFTER_MS);
    }));
    await Promise.race([early, all]);
    clearTimeout(wait);
    if (machinesKey(servers()) !== key) continue;
    if (hasChoice()) { void all.then(settle); return; }
    if (askable()) {
      await new Promise<void>((resolve) => { answered = resolve; set({ asking: true }); });
    }
    return;
  }
}

/** Seguir sem escolha, depois de falhar ao gravar mais de uma vez. */
export const skipMainMachine = () => set({ skipped: true });

/** Fecha a pergunta e solta as da abertura que esperavam por ela. */
export function closeMainMachine(): void {
  set({ asking: false });
  answered?.();
  answered = null;
}

/** Entrega a escolha em vigor a quem não a tem. */
export async function settle(): Promise<void> {
  const before = get().reads;
  try {
    const outcome = await settleMainMachine(servers(), before, get().remembered);
    if (!outcome) return;
    absorb(outcome.reads, before);
    set({ failed: outcome.failed });
  } catch (error) { report('settle', error); }
}

// Só a classe do erro: a mensagem pode citar endereço.
const report = (operacao: string, error: unknown) =>
  registrarDiag({ evento: 'main_machine.failed', nivel: 'erro', codigo: 'main_machine_failed', operacao, detalhe: error instanceof Error ? error.name : typeof error });

/** `main` e `apart` são ids de servidor do app; `page`, a máquina em cujo detalhe a falha aparece. Devolve quem não gravou; `saved` falso: nada mudou em nenhuma. */
export async function saveChoice(main: string, apart: readonly string[], page = ''): Promise<{ saved: boolean; failed: readonly MachineFailure[] }> {
  if (get().saving) return { saved: false, failed: [] };
  set({ saving: true, saveFailed: null });
  const before = get().reads;
  try {
    const outcome = await chooseMain(servers(), before, get().remembered, main, apart);
    absorb(outcome.reads, before);
    if (outcome.choice) set({ failed: outcome.failed });
    else set({ saveFailed: { page, list: outcome.failed } });
    return { saved: !!outcome.choice, failed: outcome.failed };
  } catch (error) {
    report('choose', error);
    const failed = [{ server: main, name: servers().find((s) => s.id === main)?.label ?? main, reason: m.main_machine_err_failed() }];
    set({ saveFailed: { page, list: failed } });
    return { saved: false, failed };
  } finally { set({ saving: false }); }
}

// ---- Passo a passo na tela ----

/** O envio de cada etapa fica na tela pelo menos este tempo: é o voo do ícone até a máquina. */
export const STEP_MS = 1000;
const STEP_GAP_MS = 300;

/** As três linhas uma depois da outra, por mais rápido que o servidor termine. */
export interface Pace { index: number; since: number | null; notBefore: number; steps: MainMachineSteps }
export const startPace = (notBefore: number): Pace =>
  ({ index: 0, since: null, notBefore, steps: { settings: 'waiting', keys: 'waiting', rules: 'waiting' } });

const shown = (pace: Pace, state: MainMachineStepState): MainMachineSteps => ({ ...pace.steps, [MAIN_MACHINE_STEPS[pace.index]]: state });

/** O próximo quadro e em quanto tempo olhar de novo; `wait` nulo: só outra leitura muda alguma coisa. */
export function nextPace(pace: Pace, progress: Pick<MainMachineProgress, 'machines' | 'steps'>, now: number): { pace: Pace; wait: number | null } {
  const step = MAIN_MACHINE_STEPS[pace.index];
  if (!step) return { pace, wait: null };
  if (pace.since === null) {
    // A etapa só começa na tela quando começou de verdade em alguma máquina.
    if (!progress.machines.some((machine) => machine.role === 'receives' && machine.steps[step] !== 'waiting')) return { pace, wait: null };
    if (now < pace.notBefore) return { pace, wait: pace.notBefore - now };
    return { pace: { ...pace, since: now, steps: shown(pace, 'sending') }, wait: STEP_MS };
  }
  const left = pace.since + STEP_MS - now;
  if (left > 0) return { pace, wait: left };
  const real = progress.steps[step];
  if (real !== 'done' && real !== 'failed') return { pace, wait: null };
  return { pace: { index: pace.index + 1, since: null, notBefore: now + STEP_GAP_MS, steps: shown(pace, real) }, wait: STEP_GAP_MS };
}

// ---- Diferenças ----

/** Passa da volta de um minuto das máquinas: depois disso a diferença que ainda está na lista volta a pedir o toque. */
const APPLY_MS = 90_000;

export type CardState = 'idle' | 'leaving' | 'sending' | 'done' | 'failed';
export interface DifferenceCard { difference: MainMachineDifference; state: CardState; option: DifferenceOption | null; failures: readonly MachineFailure[];
  /** O que falhou foi "Deixar como está": tentar de novo não pode mandar o item às outras. */
  leave: boolean;
  /** A máquina reiniciou no meio do envio e não sabe dele. */
  lost: boolean }

/** As diferenças de agora e as mandadas por aqui que já saíram da lista, com o andamento de cada uma. */
export function differenceCards(list: readonly Server[], reads: MainMachineReads, taps: Readonly<Record<string, DifferenceTap>>, now = Date.now()): DifferenceCard[] {
  const current = mainMachineDifferences(list, reads);
  const card = (difference: MainMachineDifference, listed: boolean): DifferenceCard => {
    const { entry } = difference;
    const tap = taps[entry];
    const base = { difference, option: tap?.option ?? null, leave: !!tap?.leave, lost: false };
    if (tap?.pending) return { ...base, state: tap.leave ? 'leaving' : 'sending', failures: [] };
    const sync = listed ? difference.sync : mainMachineSync(list, reads, entry);
    const failures = failuresOf(list, reads, entry, sync, tap);
    if (failures.length) return { ...base, state: 'failed', failures };
    // Mandada e ainda na lista: outra máquina vai aplicar na volta dela.
    if (sync?.state === 'sending' || (listed && tap && now - lastActive(tap) < APPLY_MS)) return { ...base, state: 'sending', failures: [] };
    const server = tap?.option?.server ?? '';
    // Fora da lista só porque a máquina caiu não é enviado: espera a confirmação dela.
    if (!listed) return { ...base, state: sync || equalIn(reads, server, entry) ? 'done' : 'sending', failures: [] };
    // O prazo passou e ela responde sem saber do envio, que o servidor só guarda na memória.
    if (tap && !sync && reads[server]?.state === 'ok') return { ...base, state: 'failed', failures: [], lost: true };
    return { ...base, state: 'idle', failures: [] };
  };
  const entries = new Set(current.map((one) => one.entry));
  return [...current.map((one) => card(one, true)), ...Object.values(taps).filter((tap) => !tap.leave && !entries.has(tap.difference.entry)).map((tap) => card(tap.difference, false))]
    .sort((a, b) => (a.difference.entry < b.difference.entry ? -1 : 1));
}

const lastActive = (tap: DifferenceTap): number => tap.active ?? tap.at;

/** Centenas de uma vez passam do prazo: enquanto a máquina ainda envia, as da fila dela não se dão por perdidas. */
function stillMoving(taps: MainMachineState['taps'], server: string, read: MainMachineRead, now = Date.now()): MainMachineState['taps'] {
  if (read.state !== 'ok' || !read.view.syncs.some((sync) => sync.state === 'sending')) return taps;
  const waits = (tap: DifferenceTap) => tap.option?.server === server && now - lastActive(tap) < APPLY_MS;
  return Object.fromEntries(Object.entries(taps).map(([entry, tap]) => [entry, waits(tap) ? { ...tap, active: now } : tap]));
}

/** A máquina respondeu e já não vê a diferença. */
const equalIn = (reads: MainMachineReads, server: string, entry: string): boolean => {
  const read = reads[server];
  return read?.state === 'ok' && !read.view.differences.some((one) => one.entry === entry);
};

function failuresOf(list: readonly Server[], reads: MainMachineReads, entry: string, sync: DifferenceSync | null, tap: DifferenceTap | undefined): readonly MachineFailure[] {
  if (tap?.failed.length) return tap.failed;
  if (sync?.state === 'failed') return sync.failures;
  return tap ? mainMachineFailures(list, reads).filter((one) => one.entry === entry) : [];
}

/** A falha de um toque sai quando quem falhou responde já sem a diferença: não há mais o que tentar. */
function withoutOutdated(taps: MainMachineState['taps'], reads: MainMachineReads): MainMachineState['taps'] {
  const list = servers();
  const old = Object.values(taps).filter((tap) => {
    const { entry } = tap.difference;
    const failures = tap.pending ? [] : failuresOf(list, reads, entry, mainMachineSync(list, reads, entry), tap);
    return failures.length > 0 && failures.every((one) => equalIn(reads, one.server, entry));
  });
  return old.length ? Object.fromEntries(Object.entries(taps).filter(([, tap]) => !old.includes(tap))) : taps;
}

/** Sem notícia do envio depois disso, a página para de perguntar a cada segundo. */
const SENDING_FOR_MS = 60_000;

/** De quanto em quanto tempo a página Máquinas relê: mais vezes enquanto algo está indo. */
export function pageReadMs(progress: Pick<MainMachineProgress, 'machines'>, cards: readonly DifferenceCard[], now = Date.now()): number {
  const { taps } = get();
  const recent = (card: DifferenceCard) => now - (taps[card.difference.entry]?.at ?? now) < SENDING_FOR_MS;
  return cards.some((card) => card.state === 'sending' && recent(card)) || progress.machines.some((machine) => machine.state === 'sending') ? 1_000 : 5_000;
}

function mark(differences: readonly MainMachineDifference[], tap: (difference: MainMachineDifference) => DifferenceTap | null): void {
  set((state) => {
    const taps = { ...state.taps };
    for (const difference of differences) {
      const next = tap(difference);
      if (next) taps[difference.entry] = next; else delete taps[difference.entry];
    }
    return { taps };
  });
}

/** Uma ou várias, cada uma com a opção escolhida. */
export async function sendDifferences(picks: readonly { difference: MainMachineDifference; option: DifferenceOption }[]): Promise<void> {
  const optionOf = new Map(picks.map(({ difference, option }) => [difference.entry, option]));
  const list = picks.map(({ difference }) => difference);
  const at = Date.now();
  const base = (difference: MainMachineDifference) => ({ difference, at, leave: false, option: optionOf.get(difference.entry) ?? null });
  mark(list, (difference) => ({ ...base(difference), pending: true, failed: [] }));
  const reply = await syncDifferences(servers(), picks.map(({ difference, option }) => ({ entry: difference.entry, option })));
  absorb(reply.reads, {});
  mark(list, (difference) => ({ ...base(difference), pending: false, failed: reply.failed.filter((one) => one.server === optionOf.get(difference.entry)?.server) }));
}

export async function ignoreDifferences(list: readonly MainMachineDifference[]): Promise<void> {
  const at = Date.now();
  mark(list, (difference) => ({ difference, at, leave: true, option: null, pending: true, failed: [] }));
  const reply = await leaveDifferences(servers(), list);
  absorb(reply.reads, {});
  mark(list, (difference) => {
    const failed = reply.failed.filter((one) => difference.machines.some((machine) => machine.server === one.server));
    return failed.length ? { difference, at, leave: true, option: null, pending: false, failed } : null;
  });
}

/** Ao sair da página, o que terminou não volta: a lista já diz que está igual. */
export function forgetDone(): void {
  const done = differenceCards(servers(), get().reads, get().taps).filter((card) => card.state === 'done').map((card) => card.difference);
  if (done.length) mark(done, () => null);
}

export async function seenConflicts(conflicts: readonly MainMachineConflict[]): Promise<void> {
  set({ seenFailed: [] });
  const reply = await acknowledgeConflicts(servers(), conflicts);
  absorb(reply.reads, {});
  set({ seenFailed: reply.failed });
}

/** Falta igualar alguma: o selo em Configurações e na linha Máquinas. */
export function useUnequal(): boolean {
  const list = useServers((s) => s.servers);
  // Só o sim ou não: as telas cobertas não se redesenham a cada leitura.
  return useMainMachine((s) => mainMachineDifferences(list, s.reads).length > 0);
}

/** Como ao abrir o app de novo: some o que estava na memória, fica o que foi gravado. */
export function _resetMainMachineForTests(): void {
  answered = null;
  running = null;
  nudgedAt = 0;
  set({ ...EMPTY, remembered: savedChoice() }, true);
}
