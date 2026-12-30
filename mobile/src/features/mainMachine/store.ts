import { useEffect } from 'react';
import { create } from 'zustand';
import {
  acknowledgeConflicts, chooseMain, currentMainChoice, decisionSummary, decisionTasks, differenceGroup, joinList, mainChoiceToRemember, mainMachineBatch, mainMachineCannotUndo, mainMachineDifferences,
  mainMachineFailures, mainMachineGate, mainMachineSync, MAIN_MACHINE_STEPS, newDecisionBatch, NO_CHOICES, ownUpdatableServers, parseMainChoice, readMainMachine, registrarDiag, sendDecision, settleMainMachine,
  undoMainMachine, type DecisionCard, type DecisionChoice, type DecisionChoices, type DecisionKind, type DecisionLine, type DifferenceGroup, type DifferenceSync, type MachineFailure, type MainChoice,
  type MainMachineBatch, type MainMachineConflict, type MainMachineDifference, type MainMachineProgress, type MainMachineRead, type MainMachineReads, type MainMachineStepState,
  type MainMachineSteps, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { prefs } from '../../stores/prefs';
import { useServers } from '../../stores/servers';

/** O pedido de uma entrada: fica aqui para o andamento e o resultado continuarem depois de sair da tela. */
export interface DifferenceTap {
  difference: MainMachineDifference;
  at: number;
  /** A última leitura em que a máquina dele ainda enviava alguma coisa: o prazo conta daqui. */
  active?: number;
  /** O pedido ainda não voltou. */
  pending: boolean;
  /** A quem foi pedido; vazio no que fica como está, que vai a todas as que o veem. */
  server: string;
  /** As máquinas que saem da lista quando ele termina. */
  waits: readonly string[];
  /** Quem recusou o pedido. */
  failed: readonly MachineFailure[];
}

/** O que está sendo feito, do Confirmar ao Concluir. */
export interface DecisionRun {
  at: number;
  /** Vazio: alguma máquina ligada não sabe desfazer, ou nada muda. */
  batch: string | null;
  lines: readonly DecisionLine[];
  /** O que viaja: o tipo e de onde sai; sem `server`, da principal. */
  cargo: readonly { group: DifferenceGroup; server: string }[];
}
/** `again`: os servidores que tentam de novo e ainda não deram notícia desta vez. */
export interface DecisionUndo { batch: string; at: number; pending: boolean; error: string; again: readonly string[] }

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
  /** A tela de decidir: logo depois da escolha da principal, por cima dela, ou aberta em Máquinas. */
  deciding: 'gate' | 'page' | null;
  /** O que já foi marcado e ainda não confirmado. */
  choices: DecisionChoices;
  run: DecisionRun | null;
  undo: DecisionUndo | null;
  taps: Readonly<Record<string, DifferenceTap>>;
  /** Quem recusou uma confirmação que só deixava como está: a tela já fechou, e a página Máquinas diz. */
  stayFailed: readonly MachineFailure[];
  seenFailed: readonly MachineFailure[];
}

const CHOICE_KEY = 'mainMachine.choice';
function savedChoice(): MainChoice | null {
  try { return parseMainChoice(JSON.parse(prefs.getString(CHOICE_KEY) ?? 'null')); } catch { return null; }
}

const EMPTY: Omit<MainMachineState, 'remembered'> = { reads: {}, failed: [], asking: false, checked: false, pending: false, skipped: false, saving: false, saveFailed: null,
  deciding: null, choices: NO_CHOICES, run: null, undo: null, taps: {}, stayFailed: [], seenFailed: [] };
export const useMainMachine = create<MainMachineState>(() => ({ ...EMPTY, remembered: savedChoice() }));
const get = useMainMachine.getState;
const set = useMainMachine.setState;
const servers = () => useServers.getState().servers;
const machinesKey = (list: readonly Server[]) => ownUpdatableServers(list).map((s) => `${s.id}@${s.baseUrl}`).join('|');

// ---- Leitura ----

const choiceOf = (read: MainMachineRead | undefined): MainChoice | null => (read?.state === 'ok' ? read.view.choice : null);

/** A que reiniciou ainda não comparou e responde com as listas vazias: valem as que se conhecia, até ela comparar. */
function carried(next: MainMachineRead, before: MainMachineRead | undefined): MainMachineRead {
  if (next.state !== 'ok' || next.view.compared || before?.state !== 'ok' || next.view.choice?.main !== before.view.choice?.main) return next;
  const { differences, syncs } = next.view;
  return { state: 'ok', view: { ...next.view, differences: differences.length ? differences : before.view.differences, syncs: syncs.length ? syncs : before.view.syncs } };
}

/** O lote como a máquina o mostra mudou desde a leitura anterior: ela já ouviu o pedido novo. */
function answeredAgain(undo: DecisionUndo, before: MainMachineRead | undefined, next: MainMachineRead): boolean {
  const row = (read: MainMachineRead | undefined) => (read?.state === 'ok' ? JSON.stringify(read.view.batches.find((one) => one.id === undo.batch)) : null);
  return row(before) !== null && row(next) !== null && row(before) !== row(next);
}

/** `steady`: uma falta de resposta no meio do envio não vira "desligada". */
function put(id: string, next: MainMachineRead, steady = false): void {
  const was = get().remembered;
  set((state) => {
    const before = state.reads[id];
    // Leitura pedida antes de uma gravação chega depois dela com a escolha velha.
    const known = choiceOf(before);
    const stale = next.state === 'ok' && !!known && (next.view.choice?.stamp ?? 0) < known.stamp;
    if (stale || (steady && next.state === 'offline' && before?.state === 'ok')) return state;
    const read = carried(next, before);
    // Cada leitura é um objeto novo: a que não mudou nada não redesenha as telas.
    const reads = JSON.stringify(read) === JSON.stringify(before) ? state.reads : { ...state.reads, [id]: read };
    const undo = state.undo?.again.includes(id) && answeredAgain(state.undo, before, next) ? { ...state.undo, again: state.undo.again.filter((one) => one !== id) } : state.undo;
    const remembered = mainChoiceToRemember(servers(), reads, state.remembered);
    // Toda leitura traz a escolha num objeto novo: só a que mudou conta, em disco e na tela.
    return { reads, undo, taps: stillMoving(withoutOutdated(state.taps, reads), id, next), remembered: JSON.stringify(remembered) === JSON.stringify(state.remembered) ? state.remembered : remembered };
  });
  const { remembered } = get();
  if (remembered !== was) prefs.set(CHOICE_KEY, JSON.stringify(remembered));
}

export async function readOne(server: Server, steady = false): Promise<void> {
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

/** Solta as perguntas da abertura que esperavam por esta. */
function release(): void {
  answered?.();
  answered = null;
}

/** Fecha a pergunta. `decide`: a de decidir as diferenças entra no lugar, e as da abertura esperam também por ela. */
export function closeMainMachine(decide = false): void {
  set({ asking: false, ...(decide ? { deciding: 'gate' as const } : {}) });
  if (!decide) release();
}

/** O que já foi desfeito não volta à tela: ela abre no que falta decidir. */
export const openDecision = () => set({ deciding: 'page', ...(ended(undoNow().undone) ? cleared() : {}) });

/** O que terminou sai da memória; o que ainda anda continua, e a página Máquinas o mostra. */
export function closeDecision(): void {
  set({ deciding: null, ...(decisionMoving() ? {} : cleared()) });
  release();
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

export interface TapState {
  state: 'sending' | 'done' | 'failed';
  failures: readonly MachineFailure[];
  /** A máquina reiniciou no meio do envio e não sabe dele. */
  lost: boolean;
}

/** Como está cada entrada mandada por aqui. Só conta quem ela muda: as outras, e as que saíram da lista do app, não seguram o fim. */
export function tapStates(list: readonly Server[], reads: MainMachineReads, taps: MainMachineState['taps'], now = Date.now()): Record<string, TapState> {
  const stateOf = (tap: DifferenceTap): TapState => {
    const { entry } = tap.difference;
    const at = (state: TapState['state'], failures: readonly MachineFailure[] = [], lost = false): TapState => ({ state, failures, lost });
    if (tap.pending) return at('sending');
    if (!tap.server) return tap.failed.length ? at('failed', tap.failed) : at('done');
    const sync = mainMachineSync(list, reads, entry);
    const failures = failuresOf(list, reads, entry, sync, tap);
    if (failures.length) return at('failed', failures);
    if (sync?.state === 'sending') return at('sending');
    const affected = list.filter(({ id }) => id === tap.server || tap.waits.includes(id));
    const open = affected.filter(({ id }) => !equalIn(reads, id, entry));
    // Fora da lista só porque a máquina caiu não é feito. Com o envio confirmado, a desligada recebe quando ligar; sem ele, porque
    // o servidor só o guarda na memória, cada uma precisa confirmar.
    const pending = sync ? open.filter(({ id }) => reads[id]?.state === 'ok') : open;
    if (!pending.length && (sync || affected.some(({ id }) => id === tap.server))) return at('done');
    if (now - lastActive(tap) < APPLY_MS) return at('sending');
    // Passado o prazo, quem responde e ainda vê a diferença perdeu o envio; das outras, não se sabe.
    const silent = pending.flatMap((server): MachineFailure[] => {
      const read = reads[server.id];
      if (read?.state === 'ok' && read.view.compared) return [];
      const reason = read?.state === 'ok' ? m.main_machine_err_main_unreachable() : read?.state === 'offline' ? m.main_machine_later() : m.main_machine_err_no_answer();
      return [{ server: server.id, name: server.label, reason }];
    });
    return at('failed', silent, !pending.length || silent.length < pending.length);
  };
  return Object.fromEntries(Object.entries(taps).map(([entry, tap]) => [entry, stateOf(tap)]));
}

const lastActive = (tap: DifferenceTap): number => tap.active ?? tap.at;

/** Centenas de uma vez passam do prazo: enquanto a máquina ainda envia, as da fila dela não se dão por perdidas. */
function stillMoving(taps: MainMachineState['taps'], server: string, read: MainMachineRead, now = Date.now()): MainMachineState['taps'] {
  if (read.state !== 'ok' || !read.view.syncs.some((sync) => sync.state === 'sending')) return taps;
  const waits = (tap: DifferenceTap) => tap.server === server && now - lastActive(tap) < APPLY_MS;
  return Object.fromEntries(Object.entries(taps).map(([entry, tap]) => [entry, waits(tap) ? { ...tap, active: now } : tap]));
}

/** A máquina respondeu e já não vê a diferença. */
const equalIn = (reads: MainMachineReads, server: string, entry: string): boolean => {
  const read = reads[server];
  return read?.state === 'ok' && read.view.compared && !read.view.differences.some((one) => one.entry === entry);
};

function failuresOf(list: readonly Server[], reads: MainMachineReads, entry: string, sync: DifferenceSync | null, tap: DifferenceTap): readonly MachineFailure[] {
  if (tap.failed.length) return tap.failed;
  if (sync?.state === 'failed') return sync.failures;
  return mainMachineFailures(list, reads).filter((one) => one.entry === entry);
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

/** De quanto em quanto tempo a página Máquinas relê: mais vezes enquanto algo está indo. `since`: quando começou o que ainda anda aqui. */
export function pageReadMs(progress: Pick<MainMachineProgress, 'machines'>, since: number | null, now = Date.now()): number {
  return (since !== null && now - since < SENDING_FOR_MS) || progress.machines.some((machine) => machine.state === 'sending') ? 1_000 : 5_000;
}

// ---- Decidir ----

export const pickCard = (kind: DecisionKind, choice: DecisionChoice) => set(({ choices }) => ({ choices: { ...choices, cards: { ...choices.cards, [kind]: choice } } }));
export const pickItem = (entry: string, choice: DecisionChoice) => set(({ choices }) => ({ choices: { ...choices, items: { ...choices.items, [entry]: choice } } }));

/** Faz o que foi marcado nos cartões, como a pessoa os viu ao confirmar. */
export async function runDecision(cards: readonly DecisionCard[], choices: DecisionChoices): Promise<void> {
  const { reads } = get();
  const list = servers();
  const tasks = decisionTasks(cards, choices);
  const sent = tasks.flatMap((task) => (task.path === 'ignore' ? [] : task.entries.map((one) => ({ ...one, server: task.server, copy: task.path === 'copy' }))));
  // Só deixar como está: não há andamento para mostrar, só a falha.
  if (!sent.length) {
    set({ stayFailed: [] });
    const { reads: fresh, failed } = await sendDecision(list, tasks, null, cards);
    absorb(fresh, {});
    set((state) => ({ stayFailed: failed, ...(failed.length || state.choices !== choices ? {} : { choices: NO_CHOICES }) }));
    return;
  }
  const at = Date.now();
  // Com um Hangar que não sabe desfazer, um lote seria uma promessa que ele não cumpre.
  const batch = mainMachineCannotUndo(list, reads).length ? null : newDecisionBatch();
  const cargo = new Map(sent.filter(({ keep }) => keep !== 'delete').map(({ entry, keep, server }) => {
    const one = { group: differenceGroup(entry.split('/', 1)[0]), server: keep === 'here' ? server : '' };
    return [`${one.group}:${one.server}`, one];
  }));
  const asked = new Map(sent.map((one) => [one.entry, one]));
  const run: DecisionRun = { at, batch, lines: decisionSummary(cards, choices), cargo: [...cargo.values()] };
  const taps: Record<string, DifferenceTap> = Object.fromEntries(cards.flatMap(({ items }) => items).map(({ difference }) => {
    const one = asked.get(difference.entry);
    // A cópia não troca quem já tem outra versão: essa continua diferente.
    const waits = difference.machines.filter(({ kind }) => !one?.copy || kind !== 'changed').map(({ server }) => server);
    return [difference.entry, { difference, at, pending: true, server: one?.server ?? '', waits, failed: [] }];
  }));
  set({ run, taps, undo: null, stayFailed: [], choices: NO_CHOICES });
  const reply = await sendDecision(list, tasks, batch, cards);
  absorb(reply.reads, {});
  if (get().run !== run) return;
  set((state) => ({ taps: Object.fromEntries(Object.entries(state.taps).map(([entry, tap]) =>
    [entry, { ...tap, pending: false, failed: reply.failed.filter((one) => one.entries.includes(entry)) }])) }));
}

export interface LineProgress { line: DecisionLine; state: TapState['state']; done: number; failures: string[] }
export interface RunProgress { state: TapState['state']; lines: LineProgress[] }

/** Até quantos a falha chama pelo nome; acima disto, diz quantos foram. */
const NAMED_FAILURES = 3;

/** O motivo aparece uma vez, com tudo o que falhou por ele. */
function failureTexts(line: DecisionLine, states: Readonly<Record<string, TapState>>): string[] {
  const reasons = new Map<string, string[]>();
  const add = (reason: string, name: string) => reasons.set(reason, [...(reasons.get(reason) ?? []), name]);
  const lost: string[] = [];
  for (const { difference: { entry, name } } of line.items) {
    const now = states[entry];
    if (now?.lost) lost.push(m.main_machine_send_lost({ name }));
    for (const { name: machine, reason, detail } of now?.failures ?? []) {
      add([line.effect === 'enter' ? m.main_machine_not_received({ machine, reason }) : `${machine}: ${reason}`, detail].filter(Boolean).join('\n'), name);
    }
  }
  return [...lost, ...[...reasons].map(([reason, names]) => (names.length > NAMED_FAILURES ? `${m.main_machine_group_failed_many({ count: names.length })}. ${reason}` : `${joinList(names)}. ${reason}`))];
}

/** O andamento por linha. A entrada que já saiu da memória terminou. */
export function runProgress(run: DecisionRun, states: Readonly<Record<string, TapState>>): RunProgress {
  const joined = (all: readonly TapState['state'][]) => (['sending', 'failed'] as const).find((state) => all.includes(state)) ?? 'done';
  const lines = run.lines.map((line): LineProgress => {
    const all = line.items.map(({ difference }) => states[difference.entry]?.state ?? 'done');
    return { line, state: joined(all), done: all.filter((state) => state === 'done').length, failures: failureTexts(line, states) };
  });
  return { state: joined(lines.map((line) => line.state)), lines };
}

export type UndoState = 'undoing' | 'undone' | 'partial' | 'failed';
/** O lote do que está em curso; sem nada em curso, o último que a principal guarda. */
export function batchOf(list: readonly Server[], reads: MainMachineReads, run: DecisionRun | null, undo: DecisionUndo | null, now = Date.now()): MainMachineBatch | null {
  const id = undo?.batch ?? run?.batch;
  // Passado o prazo sem notícia, vale a falha que a máquina mostra.
  return run && !id ? null : mainMachineBatch(list, reads, id ?? undefined, undo && now - undo.at < APPLY_MS ? undo.again : []);
}

/** Em que pé está o Desfazer pedido aqui, ou o que outro aparelho pediu do que foi confirmado aqui. Passado o prazo, a que não confirmou
 *  desfaz quando voltar a falar com a principal. */
export function undoState(run: DecisionRun | null, undo: DecisionUndo | null, seen: MainMachineBatch | null, now = Date.now()): { undone: UndoState | null; batch: MainMachineBatch | null } {
  if (undo?.pending) return { undone: 'undoing', batch: seen };
  const late = !!undo && now - undo.at >= APPLY_MS;
  const batch: MainMachineBatch | null = late && seen?.state === 'undoing'
    ? { ...seen, state: seen.failures.length ? 'partial' : 'undone', later: [...seen.later, ...seen.waiting], waiting: [] } : seen;
  if (batch && batch.state !== 'applied' && (undo || run)) return { undone: batch.state, batch };
  // Sem o lote, ou com ele ainda aplicado, o pedido foi aceito e falta chegar a notícia.
  return { undone: !undo ? null : undo.error || late ? 'failed' : 'undoing', batch };
}
const ended = (undone: UndoState | null): boolean => undone === 'undone' || undone === 'partial';

function undoNow() {
  const { run, undo, reads } = get();
  return undoState(run, undo, batchOf(servers(), reads, run, undo));
}

/** O Desfazer que alguma ainda não confirmou fica: é pelo prazo dele que a página diz quem faltou. */
function cleared(): Pick<MainMachineState, 'run' | 'taps' | 'undo'> {
  const { run, undo, reads } = get();
  return { run: null, taps: {}, undo: batchOf(servers(), reads, run, undo)?.state === 'undoing' ? undo : null };
}

export async function undoDecision(batch: string): Promise<void> {
  if (get().undo?.pending) return;
  const at = Date.now();
  const { reads } = get();
  set({ undo: { batch, at, pending: true, error: '', again: mainMachineBatch(servers(), reads, batch)?.retry ?? [] } });
  const { reads: fresh, error } = await undoMainMachine(servers(), reads, batch);
  absorb(fresh, {});
  // Recusado, ninguém tenta de novo: a falha de antes continua valendo.
  set(({ undo }) => (undo?.at === at ? { undo: { ...undo, pending: false, error, again: error ? [] : undo.again } } : {}));
}

/** Desde quando algo ainda anda, para ler mais vezes; `null`: nada. */
export function movingSince(run: DecisionRun | null, progress: RunProgress | null, undo: DecisionUndo | null, undone: UndoState | null): number | null {
  if (undo && undone === 'undoing') return undo.at;
  // Desfeito, o que voltou à lista não é um envio que falta chegar.
  return run && progress?.state === 'sending' && (!undone || undone === 'failed') ? run.at : null;
}

function decisionMoving(): boolean {
  const { run, taps, undo, reads } = get();
  return movingSince(run, run && runProgress(run, tapStates(servers(), reads, taps)), undo, undoNow().undone) !== null;
}

/** Ao sair da página, o que terminou bem não volta: a lista já diz como ficou. */
export function forgetDone(): void {
  const { run, taps, undo, reads, deciding } = get();
  if (deciding) return;
  set({ stayFailed: [] });
  if (decisionMoving()) return;
  const failed = !!run && !ended(undoNow().undone) && runProgress(run, tapStates(servers(), reads, taps)).state === 'failed';
  const next = cleared();
  set({ ...(failed ? {} : { run: next.run, taps: next.taps }), ...(undo?.error ? {} : { undo: next.undo }) });
}

export async function seenConflicts(conflicts: readonly MainMachineConflict[]): Promise<void> {
  set({ seenFailed: [] });
  const reply = await acknowledgeConflicts(servers(), conflicts);
  absorb(reply.reads, {});
  set({ seenFailed: reply.failed });
}

/** Falta decidir alguma: o selo em Configurações e na linha Máquinas. */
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
