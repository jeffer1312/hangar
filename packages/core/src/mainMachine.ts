// A máquina principal vista do app: quando perguntar, gravar a escolha em todas e juntar o que cada uma responde.
// O nativo repete a regra em `desktop-native/src/api/main_machine.rs`; os casos dos dois moram em `mainMachine.fixtures.json`.
import { apiFetchForServer, isNoResponse } from './api';
import { configSyncItemLabel, configSyncPath, type ConfigSyncItem } from './configSync';
import { registrar as registerDiagnostic } from './diag';
import { joinList } from './format';
import { isOwnMachine } from './machineImport';
import { knownMachineId } from './machineMove';
import { ownerAddress, peerSecret, readMachinePeers, registerPeer, type MachinePeer } from './machinePeers';
import * as m from './paraglide/messages';
import { isMissingRoute } from './pluginUi';
import type { Server } from './servers';
import { ownUpdatableServers } from './updateAll';

export const MAIN_MACHINE_STEPS = ['settings', 'keys', 'rules'] as const;
export type MainMachineStep = (typeof MAIN_MACHINE_STEPS)[number];
export type MainMachineStepState = 'waiting' | 'sending' | 'done' | 'failed';
export type MainMachineSteps = Record<MainMachineStep, MainMachineStepState>;

/** `main` e `apart` são identificadores de máquina. Entre duas escolhas vale a de maior `stamp`, e no empate a de maior `origin`. */
export interface MainChoice { main: string; apart: string[]; stamp: number; origin: string }

export type DifferenceKind = 'only_here' | 'only_main' | 'changed' | 'gone_here' | 'gone_main';
export type DifferenceKeep = 'here' | 'main' | 'delete';
interface EntryRow { entry: string; name?: string }
export interface MainMachineView {
  machine: string;
  choice: MainChoice | null;
  /** Esta máquina é a principal ou tem a ligação com ela. */
  mainKnown: boolean;
  steps: MainMachineSteps;
  error: string | null;
  failures: (EntryRow & { code: string })[];
  /** `reason`: `both`, `first`, `release` ou `delete`. */
  conflicts: (EntryRow & { at: number; backup: string; reason: string })[];
  /** `version` igual em duas máquinas: o mesmo conteúdo. `null`: não existe nela, ou o servidor não disse. */
  differences: (EntryRow & { kind: DifferenceKind; canDelete: boolean; version: string | null })[];
  syncs: { id: string; entry: string; state: 'sending' | 'done' | 'failed'; code?: string; detail?: string }[];
}

export type MainMachineRead =
  | { state: 'ok'; view: MainMachineView }
  | { state: 'offline' | 'refused' | 'outdated' }
  | { state: 'failed'; reason: string };
/** Pelo id do servidor no app; sem a chave, ainda está lendo. */
export type MainMachineReads = Readonly<Record<string, MainMachineRead>>;

type Fields = Record<string, unknown>;
const object = (value: unknown): value is Fields => !!value && typeof value === 'object' && !Array.isArray(value);
const KINDS: readonly unknown[] = ['only_here', 'only_main', 'changed', 'gone_here', 'gone_main'];

/** A escolha como veio da rede ou do disco; `null`: não é uma. */
export function parseMainChoice(value: unknown): MainChoice | null {
  if (!object(value) || typeof value.main !== 'string' || typeof value.stamp !== 'number') return null;
  const apart = Array.isArray(value.apart) ? value.apart.filter((id): id is string => typeof id === 'string') : [];
  return { main: value.main, apart, stamp: value.stamp, origin: typeof value.origin === 'string' ? value.origin : '' };
}

function stepState(value: unknown): MainMachineStepState {
  return value === 'sending' || value === 'done' || value === 'failed' ? value : 'waiting';
}

/** As linhas que esta versão entende: a de um servidor mais novo não derruba a leitura. */
function rows<T>(value: unknown, parse: (row: Fields) => T | null): T[] {
  return (Array.isArray(value) ? value : []).flatMap((row: unknown) => {
    const parsed = object(row) && typeof row.entry === 'string' ? parse(row) : null;
    return parsed ? [parsed] : [];
  });
}
const named = (row: Fields): EntryRow => ({ entry: row.entry as string, ...(typeof row.name === 'string' ? { name: row.name } : {}) });

export function parseMainMachine(data: unknown): MainMachineView | null {
  if (!object(data) || typeof data.machine !== 'string') return null;
  const choice = data.choice == null ? null : parseMainChoice(data.choice);
  if (data.choice != null && !choice) return null;
  const steps = object(data.steps) ? data.steps : {};
  return {
    machine: data.machine,
    choice,
    mainKnown: data.main_known === true,
    steps: { settings: stepState(steps.settings), keys: stepState(steps.keys), rules: stepState(steps.rules) },
    error: typeof data.error === 'string' ? data.error : null,
    failures: rows(data.failures, (row) => typeof row.code === 'string' ? { ...named(row), code: row.code } : null),
    conflicts: rows(data.conflicts, (row) => typeof row.at === 'number'
      ? { ...named(row), at: row.at, backup: typeof row.backup === 'string' ? row.backup : '',
        reason: typeof row.reason === 'string' ? row.reason : 'both' } : null),
    differences: rows(data.differences, (row) => KINDS.includes(row.kind)
      ? { ...named(row), kind: row.kind as DifferenceKind, canDelete: row.can_delete === true, version: typeof row.version === 'string' ? row.version : null } : null),
    syncs: rows(data.syncs, (row) => typeof row.id === 'string' && (row.state === 'sending' || row.state === 'done' || row.state === 'failed')
      ? { id: row.id, entry: row.entry as string, state: row.state, ...(typeof row.code === 'string' ? { code: row.code } : {}),
        ...(typeof row.detail === 'string' ? { detail: row.detail } : {}) } : null),
  };
}

// ---- Motivos ----

const CODES: Record<string, () => string> = {
  main_machine_no_identifier: m.main_machine_err_no_identifier,
  main_machine_not_linked: m.main_machine_err_not_linked,
  main_machine_outdated: m.main_machine_err_main_outdated,
  main_machine_token_refused: m.main_machine_err_token,
  main_machine_main_offline: m.main_machine_err_main_offline,
  main_machine_main_unreachable: m.main_machine_err_main_unreachable,
  main_machine_main_unknown: m.main_machine_err_main_unknown,
  main_machine_not_main: m.main_machine_err_settling,
  main_machine_apart: m.main_machine_err_settling,
  main_machine_unavailable: m.main_machine_err_unavailable,
  main_machine_failed: m.main_machine_err_failed,
  main_machine_not_automatic: m.main_machine_err_failed,
  main_machine_invalid: m.main_machine_err_invalid,
  main_machine_older_version: m.main_machine_err_older,
  main_machine_no_difference: m.main_machine_err_same,
  config_sync_busy: m.main_machine_err_busy,
  config_sync_failed: m.main_machine_err_failed,
  config_sync_item_failed: m.main_machine_err_failed,
  config_sync_item_missing: m.main_machine_err_failed,
  config_sync_invalid_bundle: m.main_machine_err_failed,
  config_sync_runtime_failed: m.main_machine_err_failed,
  config_sync_account_failed: m.main_machine_err_failed,
  config_sync_unavailable: m.main_machine_err_failed,
  config_sync_after_failed: m.main_machine_err_failed,
  config_sync_version: m.main_machine_err_older,
  config_sync_pref_unknown: m.main_machine_err_older,
  config_sync_unknown_item: m.main_machine_err_older,
  config_sync_entry_unsupported: m.main_machine_err_older,
  config_sync_hangar_outdated: m.main_machine_err_older,
  config_sync_unreadable: m.main_machine_err_unreadable,
  config_sync_invalid_json: m.main_machine_err_unreadable,
  config_sync_invalid_toml: m.main_machine_err_unreadable,
  config_sync_broken_link: m.main_machine_err_link,
  config_sync_link_cycle: m.main_machine_err_link,
  config_sync_link_target_missing: m.main_machine_err_link,
  config_sync_pref_rejected: m.main_machine_err_rejected,
  config_sync_invalid_entry: m.main_machine_err_rejected,
  config_sync_runtime_invalid: m.main_machine_err_rejected,
  config_sync_unsupported_value: m.main_machine_err_rejected,
  config_sync_key_missing: m.main_machine_err_key_missing,
  config_sync_local_address: m.main_machine_err_local,
  config_sync_local_only: m.main_machine_err_local,
  config_sync_changed: m.main_machine_err_changed,
  config_sync_item_changed: m.main_machine_err_changed,
  config_sync_entry_missing: m.main_machine_err_changed,
  config_sync_io: m.main_machine_err_write,
  config_sync_rollback_failed: m.main_machine_err_write,
  config_sync_bundle_too_big: m.main_machine_err_too_big,
  config_sync_plugin_failed: m.main_machine_err_plugin,
  config_sync_marketplace_failed: m.main_machine_err_marketplace,
  config_sync_marketplace_unknown: m.main_machine_err_marketplace,
  config_sync_missing_program: m.main_machine_err_program,
  config_sync_hangar_skill_kept: m.main_machine_err_kept,
  config_sync_script_differs: m.main_machine_err_script,
  config_sync_claude_outdated: m.main_machine_err_claude_old,
};
const own = <T,>(table: Record<string, T>, key: string): T | undefined =>
  Object.prototype.hasOwnProperty.call(table, key) ? table[key] : undefined;

/** O que houve e o que fazer. Código que o app não conhece leva a frase geral, nunca o código cru. */
export function mainMachineCodeText(code: string): string {
  return (own(CODES, code) ?? m.main_machine_err_failed)();
}

/** As frases que prometem nova tentativa, para o toque da pessoa: o servidor não o repete. */
const TAP_TEXT = new Map<() => string, () => string>([
  [m.main_machine_err_failed, m.main_machine_tap_failed],
  [m.main_machine_err_changed, m.main_machine_tap_changed],
  [m.main_machine_err_busy, m.main_machine_tap_busy],
  [m.main_machine_err_main_offline, m.main_machine_tap_main_offline],
  [m.main_machine_err_settling, m.main_machine_tap_settling],
]);

/** `mainMachineCodeText` para o que a pessoa mandou enviar. */
export function mainMachineTapText(code: string): string {
  const general = own(CODES, code) ?? m.main_machine_err_failed;
  return (TAP_TEXT.get(general) ?? general)();
}

const errorFields = (error: unknown): Fields => (object(error) ? error : {});

/** O cliente recusa a máquina que não provou quem é com um 409 dele: ninguém respondeu, quase sempre porque está desligada. */
const unproven = (error: unknown): boolean => errorFields(error).code === 'server_identity_unconfirmed';

/** O 502 a 504 sem código que o app conheça é de quem está no caminho: a máquina não respondeu. */
function gatewayDown(error: unknown): boolean {
  const { status, code } = errorFields(error);
  return typeof status === 'number' && status >= 502 && status <= 504 && !(typeof code === 'string' && own(CODES, code));
}

function reasonOf(error: unknown, codeText: (code: string) => string = mainMachineCodeText): string {
  const { status, code } = errorFields(error);
  if (typeof code === 'string' && own(CODES, code)) return codeText(code);
  if (status === 401 || status === 403) return m.main_machine_refused();
  if (isMissingRoute(error)) return m.main_machine_outdated();
  if (unproven(error) || gatewayDown(error) || isNoResponse(error)) return m.main_machine_err_no_answer();
  if (error instanceof SyntaxError) return m.mobile_machines_invalid_response();
  // O cliente põe o status na frente da frase do servidor.
  return error instanceof Error && error.message ? error.message.replace(/^\d{3}: /, '') : codeText('');
}

const invalidReply = () => Object.assign(new Error(m.mobile_machines_invalid_response()), { invalid: true });

function failedRead(error: unknown): MainMachineRead {
  const { status, invalid } = errorFields(error);
  if (status === 401 || status === 403) return { state: 'refused' };
  if (isMissingRoute(error)) return { state: 'outdated' };
  if (unproven(error) || gatewayDown(error) || (status === undefined && !(error instanceof SyntaxError) && !invalid)) return { state: 'offline' };
  return { state: 'failed', reason: reasonOf(error) };
}

// ---- Leitura ----

/** A primeira conexão por um relay da Tailscale passa dos prazos curtos. */
const READ_MS = 15_000;
const WRITE_MS = 20_000;

async function request(server: Server, path: string, init?: RequestInit): Promise<unknown> {
  try { return await apiFetchForServer<unknown>(server, `/api/main-machine${path}`, init, init ? WRITE_MS : READ_MS, true); }
  catch (error) {
    if (errorFields(error).status !== undefined || error instanceof SyntaxError) throw error;
    // O prazo estourado chega com um texto fixo, fora do idioma do app.
    throw new Error(m.main_machine_err_no_answer(), { cause: error });
  }
}

async function call(server: Server, path: string, init?: RequestInit): Promise<MainMachineView> {
  const view = parseMainMachine(await request(server, path, init));
  if (!view) throw invalidReply();
  return view;
}
const send = (method: string, body: unknown): RequestInit => ({ method, body: JSON.stringify(body) });

/** Nunca rejeita: a falha é o estado da máquina. */
export async function readMainMachine(server: Server): Promise<MainMachineRead> {
  try { return { state: 'ok', view: await call(server, '') }; }
  catch (error) { return failedRead(error); }
}

interface Machine { server: Server; id: string; read: MainMachineRead | undefined; view: MainMachineView | undefined }
const knownId = (server: Server): string => knownMachineId(server) ?? '';

/** Uma por máquina: dois endereços da mesma viram um, de preferência o que respondeu. */
function machinesOf(servers: readonly Server[], reads: MainMachineReads): Machine[] {
  const machines: Machine[] = [];
  for (const server of ownUpdatableServers(servers)) {
    const read = reads[server.id];
    const view = read?.state === 'ok' ? read.view : undefined;
    const machine = { server, id: view ? view.machine : knownId(server), read, view };
    const at = machine.id ? machines.findIndex((other) => other.id === machine.id) : -1;
    if (at < 0) machines.push(machine);
    else if (view && !machines[at].view) machines[at] = machine;
  }
  return machines;
}

const newer = (a: MainChoice, b: MainChoice): boolean => a.stamp > b.stamp || (a.stamp === b.stamp && a.origin > b.origin);

/** A escolha em vigor. A que aponta para uma máquina que ninguém conhece vale como nenhuma. `remembered` é a última que este app viu
 *  (`mainChoiceToRemember`): só com quem não a recebeu no ar, é ela que evita perguntar de novo. */
export function currentMainChoice(servers: readonly Server[], reads: MainMachineReads, remembered: MainChoice | null): MainChoice | null {
  const views = machinesOf(servers, reads).flatMap(({ view }) => view ? [view] : []);
  const idOf = (server: Server): string => { const read = reads[server.id]; return read?.state === 'ok' ? read.view.machine : knownId(server); };
  const newest = views.reduce<MainChoice | null>((best, view) => view.choice && (!best || newer(view.choice, best)) ? view.choice : best, null);
  // Só com a separada no ar, ela pode não ter a ligação: o app ainda reconhece a principal desligada pelo nome.
  const known = (choice: MainChoice) => choice.main !== '' && (servers.some((server) => isOwnMachine(server) && idOf(server) === choice.main)
    || views.some((view) => view.mainKnown && view.choice?.main === choice.main));
  if (remembered && (!newest || newer(remembered, newest)) && known(remembered)) return remembered;
  return newest && known(newest) ? newest : null;
}

/** O que guardar em disco a cada leitura e gravação, para passar como `remembered`; `parseMainChoice` lê de volta. Sem escolha à vista, a
 *  guardada fica: a que deixou de valer já não conta em `currentMainChoice`. */
export function mainChoiceToRemember(servers: readonly Server[], reads: MainMachineReads, remembered: MainChoice | null): MainChoice | null {
  return currentMainChoice(servers, reads, remembered) ?? remembered;
}

// ---- Quando perguntar ----

export type GateStatus = 'reading' | 'on' | 'offline' | 'refused' | 'outdated' | 'unnamed' | 'failed';
export interface GateMachine {
  /** Id do servidor no app; é o que `chooseMain` recebe. */
  server: string;
  name: string;
  status: GateStatus;
  /** A frase embaixo do nome. */
  text: string;
  choosable: boolean;
  /** Dá para deixá-la separada: o app sabe o identificador dela. */
  separable: boolean;
}
export interface MainMachineGate { ask: boolean; machines: GateMachine[] }

const GATE_TEXT: Record<Exclude<GateStatus, 'failed'>, () => string> = {
  reading: m.main_machine_reading,
  on: m.main_machine_on,
  offline: m.main_machine_later,
  refused: m.main_machine_refused,
  outdated: m.main_machine_outdated,
  unnamed: m.main_machine_unnamed,
};

function gateMachine({ server, id, read, view }: Machine): GateMachine {
  const status: GateStatus = !read ? 'reading' : read.state !== 'ok' ? read.state : view?.machine ? 'on' : 'unnamed';
  return {
    server: server.id, name: server.label, status, choosable: status === 'on', separable: id !== '',
    text: read?.state === 'failed' ? read.reason : status === 'failed' ? m.main_machine_err_failed() : GATE_TEXT[status](),
  };
}

/** A pergunta obrigatória: só com todas já lidas, para não perguntar o que uma delas ia responder. A desligada sem identificador não
 *  conta: pode ser outro endereço de uma que respondeu. */
export function mainMachineGate(servers: readonly Server[], reads: MainMachineReads, remembered: MainChoice | null): MainMachineGate {
  const machines = machinesOf(servers, reads).map(gateMachine);
  const ask = machines.filter((machine) => machine.status !== 'offline' || machine.separable).length > 1 && machines.every((machine) => machine.status !== 'reading')
    && machines.some((machine) => machine.choosable) && !currentMainChoice(servers, reads, remembered);
  return { ask, machines };
}

// ---- Gravar ----

export interface MachineFailure {
  server: string;
  name: string;
  reason: string;
  /** Para mostrar embaixo do motivo: o que o programa respondeu, quando respondeu. */
  detail?: string;
}
export interface MainMachineOutcome {
  /** `null`: a principal não gravou, e nada mudou em nenhuma. */
  choice: MainChoice | null;
  /** As leituras que chegaram, com o que cada máquina respondeu ao gravar. */
  reads: MainMachineReads;
  /** Estavam no ar e não gravaram ou não se ligaram: "Tentar de novo" repete tudo sem estrago. */
  failed: MachineFailure[];
}

const failureOf = (server: Server, reason: string): MachineFailure => ({ server: server.id, name: server.label, reason });

/** O caminho de volta só adianta o aviso da principal: sem ele a máquina ainda a confere a cada minuto. */
function backLinkFailed(main: Server, error: unknown): null {
  registerDiagnostic({ evento: 'machines.request_failed', etapa: 'main_back_link', nivel: 'aviso', codigo: String(errorFields(error).status ?? 'erro') }, main.baseUrl);
  return null;
}

/** Liga `machine` à principal onde falta. A ligação que já existe não se regrava: trocar o endereço dela derruba a rota do Connect.
 *  Sem a senha da principal neste aparelho nada é gravado, e a máquina aparece como "Falta ligar". */
async function link(main: Server, choice: MainChoice, machine: Machine, mainPeers: MachinePeer[] | null, signal: AbortSignal): Promise<void> {
  const view = machine.view;
  const linked = (view?.choice?.main === choice.main && view.mainKnown)
    || (await readMachinePeers(machine.server, signal)).some((peer) => peer.id === choice.main);
  const secret = peerSecret(main);
  if (!linked && secret) await registerPeer(machine.server, choice.main, await ownerAddress(main, signal), secret, signal);
  const back = peerSecret(machine.server);
  if (!mainPeers || !back || mainPeers.some((peer) => peer.id === machine.id)) return;
  try { await registerPeer(main, machine.id, await ownerAddress(machine.server, signal), back, signal); }
  catch (error) { backLinkFailed(main, error); }
}

async function deliver(servers: readonly Server[], reads: MainMachineReads, choice: MainChoice): Promise<MainMachineOutcome> {
  const machines = machinesOf(servers, reads);
  const main = machines.find((machine) => machine.id === choice.main);
  const signal = AbortSignal.timeout(60_000);
  const mainPeers = main?.view ? await readMachinePeers(main.server, signal).catch((error: unknown) => backLinkFailed(main.server, error)) : null;
  const next: Record<string, MainMachineRead> = { ...reads };
  const failed: MachineFailure[] = [];
  await Promise.all(machines.map(async (machine) => {
    const view = machine.view;
    if (!view?.machine) return;
    let reason = '';
    // A ligação vai antes da escolha: é a escolha que começa a primeira sincronização.
    if (main && machine !== main && !choice.apart.includes(machine.id)) {
      try { await link(main.server, choice, machine, mainPeers, signal); } catch (error) { reason = reasonOf(error); }
    }
    if (!view.choice || newer(choice, view.choice)) {
      const { stamp, origin } = choice;
      try { next[machine.server.id] = { state: 'ok', view: await call(machine.server, '', send('PUT', { main: choice.main, apart: choice.apart, version: { stamp, origin } })) }; }
      catch (error) { reason = reasonOf(error); }
    }
    if (reason) failed.push(failureOf(machine.server, reason));
  }));
  return { choice, reads: next, failed };
}

/** Grava a escolha na principal e, com o mesmo carimbo, em toda outra que responde; liga à principal as que recebem.
 *  `main` e `apart` são ids de servidor do app (`GateMachine.server`). */
export async function chooseMain(servers: readonly Server[], reads: MainMachineReads, remembered: MainChoice | null, main: string, apart: readonly string[]): Promise<MainMachineOutcome> {
  const machines = machinesOf(servers, reads);
  const target = machines.find((machine) => machine.server.id === main);
  if (!target?.view?.machine) {
    if (!target) return { choice: null, reads, failed: [] };
    const { status, text } = gateMachine(target);
    return { choice: null, reads, failed: [failureOf(target.server, status === 'offline' ? m.main_machine_tap_main_offline() : text)] };
  }
  const known = Math.max(0, remembered?.stamp ?? 0, ...machines.map((machine) => machine.view?.choice?.stamp ?? 0));
  const ids = machines.filter((machine) => machine.id && machine !== target && apart.includes(machine.server.id)).map((machine) => machine.id);
  // A separada desativada aqui, ou que só outro aparelho conhece, continua separada.
  const unseen = (currentMainChoice(servers, reads, remembered)?.apart ?? []).filter((id) => id !== target.id && !machines.some((machine) => machine.id === id));
  let view: MainMachineView;
  try { view = await call(target.server, '', send('PUT', { main: target.id, apart: [...ids, ...unseen], known })); }
  catch (error) { return { choice: null, reads, failed: [failureOf(target.server, reasonOf(error))] }; }
  if (!view.choice) return { choice: null, reads, failed: [failureOf(target.server, invalidReply().message)] };
  return deliver(servers, { ...reads, [target.server.id]: { state: 'ok', view } }, view.choice);
}

/** Quem chegou depois: a que responde sem a escolha, com uma mais velha ou sem ligação com a principal recebe as duas, sem perguntar.
 *  Ao abrir o app e ao adicionar máquina. `null`: ainda não há escolha. */
export async function settleMainMachine(servers: readonly Server[], reads: MainMachineReads, remembered: MainChoice | null): Promise<MainMachineOutcome | null> {
  const choice = currentMainChoice(servers, reads, remembered);
  return choice && deliver(servers, reads, choice);
}

// ---- Andamento ----

export type MachineProgressState = 'waiting' | 'sending' | 'done' | 'failed' | 'later' | 'unlinked' | 'apart';
export interface MachineProgress {
  server: string;
  name: string;
  role: 'main' | 'receives' | 'apart';
  state: MachineProgressState;
  /** Um pacote parte para esta máquina quando a etapa dela entra em `sending`; `done` é a confirmação. */
  steps: MainMachineSteps;
  /** Por que falhou, espera ou ficou para depois; vazio quando não há o que dizer. */
  reason: string;
  differences: number;
}
export interface MainMachineProgress {
  choice: MainChoice | null;
  machines: MachineProgress[];
  /** As três linhas: cada etapa vista em todas as que recebem agora. */
  steps: MainMachineSteps;
  /** Ninguém mais espera nem recebe: falha, "Falta ligar" e desligada já contam como desfecho. */
  finished: boolean;
}

/** Passam sozinhos na volta seguinte. */
const PASSING = ['main_machine_main_offline', 'main_machine_not_main', 'main_machine_apart', 'config_sync_busy'];
const steps = (state: MainMachineStepState): MainMachineSteps => ({ settings: state, keys: state, rules: state });

function receiving(view: MainMachineView, choice: MainChoice, failure: MachineFailure | undefined): Pick<MachineProgress, 'state' | 'reason'> {
  if (!view.choice || newer(choice, view.choice)) return failure ? { state: 'failed', reason: failure.reason } : { state: 'waiting', reason: '' };
  if (view.error === 'main_machine_not_linked' || (!view.mainKnown && view.error !== 'main_machine_main_unknown')) {
    return failure ? { state: 'failed', reason: failure.reason } : { state: 'unlinked', reason: m.main_machine_unlinked_hint() };
  }
  if (view.error) return { state: PASSING.includes(view.error) ? 'waiting' : 'failed', reason: mainMachineCodeText(view.error) };
  const states = Object.values(view.steps);
  if (states.includes('sending')) return { state: 'sending', reason: '' };
  if (states.includes('failed')) return { state: 'failed', reason: mainMachineCodeText(view.failures[0]?.code ?? '') };
  return { state: states.includes('waiting') ? 'waiting' : 'done', reason: '' };
}

function machineProgress(machine: Machine, choice: MainChoice, failed: readonly MachineFailure[]): MachineProgress {
  const { server, id, read, view } = machine;
  const role = id !== '' && id === choice.main ? 'main' : id !== '' && choice.apart.includes(id) ? 'apart' : 'receives';
  const base = { server: server.id, name: server.label, role, steps: steps('waiting'), differences: 0 } as const;
  if (role === 'apart') return { ...base, state: 'apart', reason: '' };
  if (!read) return { ...base, state: 'waiting', reason: '' };
  if (read.state === 'offline') return { ...base, state: 'later', reason: role === 'main' ? m.main_machine_err_main_offline() : m.main_machine_later() };
  if (!view?.machine) return { ...base, state: 'failed', reason: gateMachine(machine).text };
  if (role === 'main') return { ...base, state: 'done', steps: steps('done'), reason: '' };
  const failure = failed.find((one) => one.server === server.id);
  return { ...base, ...receiving(view, choice, failure), steps: view.steps, differences: view.differences.length };
}

/** Quem falhou por inteiro, sem etapa nenhuma, não segura as três linhas dos outros. */
const counts = (machine: MachineProgress): boolean => ['waiting', 'sending', 'done'].includes(machine.state)
  || (machine.state === 'failed' && Object.values(machine.steps).includes('failed'));

/** `failed` é o da gravação (`MainMachineOutcome.failed`); a releitura seguinte o vence. */
export function mainMachineProgress(servers: readonly Server[], reads: MainMachineReads, remembered: MainChoice | null, failed: readonly MachineFailure[]): MainMachineProgress {
  const choice = currentMainChoice(servers, reads, remembered);
  if (!choice) return { choice, machines: [], steps: steps('waiting'), finished: false };
  const known = machinesOf(servers, reads);
  const cut = known.filter(({ view }) => view?.error === 'main_machine_main_unreachable').map(({ server }) => server.label);
  const machines = known.map((machine) => machineProgress(machine, choice, failed))
    .map((machine) => machine.role === 'main' && !machine.reason && cut.length
      ? { ...machine, reason: m.main_machine_main_unreached({ machines: joinList(cut) }) } : machine);
  const receivers = machines.filter((machine) => machine.role === 'receives');
  const joined = (step: MainMachineStep): MainMachineStepState => {
    const states = receivers.filter(counts).map((machine) => machine.steps[step]);
    return (['sending', 'waiting', 'failed'] as const).find((state) => states.includes(state)) ?? (states.length || !receivers.length ? 'done' : 'waiting');
  };
  return {
    choice, machines, steps: { settings: joined('settings'), keys: joined('keys'), rules: joined('rules') },
    finished: receivers.every((machine) => machine.state !== 'waiting' && machine.state !== 'sending'),
  };
}

// ---- Nomes ----

const PREFS: Record<string, () => string> = {
  'service:transcription': m.main_machine_name_transcription,
  'service:organization': m.main_machine_name_organization,
  'service:briefing': m.main_machine_name_briefing,
  'service:jev': m.main_machine_name_jev,
  'service:jev_text': m.main_machine_name_jev_text,
  'service:jev_aux': m.main_machine_name_jev_aux,
  'service:elevenlabs': m.main_machine_name_elevenlabs,
  upload_retention_days: m.native_server_keep_attachments,
  notify_finished: m.native_server_notify_finished,
  finish_min_seconds: m.native_server_short_turn,
  notify_dead: m.native_server_notify_dead,
  stall_seconds: m.native_server_stall,
  automations: m.native_server_automations,
  codex_sync: m.harness_codex_automatica,
  codex_extended_context: m.main_machine_name_codex_context,
  codex_memory_import: m.harness_codex_memoria,
  claude_statusline_update: m.harness_claude_statusline_atualizar,
  claude_function_hooks: m.harness_claude_function_hooks,
  dictation_include_recent_messages: m.native_voice_recent_messages,
  jev_padrao: m.native_server_jev_default,
  headless_default: m.main_machine_name_headless,
  tts_max_chars: m.native_voice_max_chars,
  tts_stability: m.native_voice_tune_stability,
  tts_similarity_boost: m.native_voice_tune_similarity,
  tts_style: m.native_voice_tune_style,
  tts_speed: m.native_voice_tune_speed,
  dictation_max_minutes: m.native_voice_dictation_max,
  ditado_vocabulario: m.native_voice_vocabulary,
  ditado_estilo: m.native_dictation_style,
  dictation_claude_model: m.main_machine_name_dictation_model,
  dictation_codex_model: m.main_machine_name_dictation_model,
  shortcuts: m.native_settings_page_shortcuts,
  worktrees: m.native_settings_page_worktrees,
  placement: m.native_settings_page_placement,
};
const SETTINGS: Record<string, () => string> = {
  options: m.main_machine_name_session_options,
  auto_hide: m.main_machine_name_auto_hide,
};

const CODEX: Record<string, () => string> = {
  mcp_servers: m.main_machine_name_codex_mcp,
  shell_environment_policy: m.main_machine_name_codex_env,
};

const itemOf = (entry: string): string => entry.split('/', 1)[0];

function defaultName(scope: string): string {
  let provider = scope;
  try { const parts: unknown = JSON.parse(scope); if (Array.isArray(parts) && typeof parts[0] === 'string') provider = parts[0]; } catch { /* escopo de outra versão */ }
  return m.main_machine_name_default({ name: provider });
}

/** O nome da entrada para quem lê. `name` é o que o servidor mandou, e vence, menos nos hooks: lá ele é o nome técnico do evento. */
export function mainMachineEntryName(entry: string, name?: string): string {
  const item = itemOf(entry);
  if (name && item !== 'claude_hooks') return name;
  const key = entry.slice(item.length + 1);
  // O item inteiro, quando o arquivo dele não se lê.
  if (!key) return configSyncItemLabel(item as ConfigSyncItem);
  if (key.startsWith('ref:')) return configSyncPath(key.slice(4));
  switch (item) {
    case 'hangar_prefs': return own(PREFS, key)?.() ?? key;
    case 'hangar_settings': return key.startsWith('defaults:') ? defaultName(key.slice(9)) : own(SETTINGS, key)?.() ?? key;
    case 'api_keys': return key === 'binding/memory_semantic' ? m.main_machine_name_memory_key() : m.main_machine_name_api_key();
    case 'claude_skills': return key.replace(/^skills\//, '');
    case 'claude_hooks':
      if (key === 'statusLine') return m.main_machine_name_status_line();
      return key.startsWith('hooks:') ? m.main_machine_name_hook({ name: key.slice(6) }) : key.replace(/^hooks\//, '');
    case 'claude_plugins': return key.replace(/^(?:plugin|marketplace):/, '');
    case 'codex': { const setting = key.replace(/^config:/, ''); return own(CODEX, setting)?.() ?? setting; }
    default: return key;
  }
}

/** O botão da escolha; `receivers`: quantas ficaram marcadas. */
export function mainMachineLinkText(main: string, receivers: number): string {
  if (!receivers) return m.main_machine_link_none({ machine: main });
  return receivers === 1 ? m.main_machine_link_one() : m.main_machine_link_many({ count: receivers });
}

/** A frase do fim, com as desligadas que ainda vão receber. */
export function mainMachineDoneText(progress: Pick<MainMachineProgress, 'machines'>): string {
  if (!progress.machines.some((machine) => machine.role === 'receives')) return m.main_machine_done_alone();
  const later = progress.machines.filter((machine) => machine.state === 'later').map((machine) => machine.name);
  if (!later.length) return m.main_machine_done_body();
  return later.length === 1 ? m.main_machine_done_later_one({ machine: later[0] }) : m.main_machine_done_later_many({ machines: joinList(later) });
}

export const mainMachineEqualText = (equal: boolean): string => (equal ? m.main_machine_all_equal() : m.main_machine_unequal());

// ---- Diferenças ----

/** Um botão da diferença: a quem mandar o pedido e o que fica valendo em todas. */
export interface DifferenceOption { keep: DifferenceKeep; server: string; text: string;
  /** Só copia para quem não tem: outra versão, mesmo a de uma máquina desligada, fica como está. */
  missing: boolean }
export interface MachineDifference { server: string; name: string; kind: DifferenceKind }
export interface MainMachineDifference {
  entry: string;
  /** O item da configuração (`claude_skills`, …): agrupa a lista. */
  item: string;
  name: string;
  kind: 'new' | 'changed' | 'gone';
  title: string;
  detail: string;
  machines: MachineDifference[];
  /** Mais de uma: a pessoa escolhe. Apagar em todas vem por último, e as telas pedem confirmação. */
  options: DifferenceOption[];
  sync: DifferenceSync | null;
}
export interface DifferenceSync { state: 'sending' | 'done' | 'failed'; failures: MachineFailure[] }

const NEW: Record<string, (p: { machine: string }) => string> = {
  claude_instructions: m.main_machine_new_claude_instructions,
  claude_skills: m.main_machine_new_claude_skills,
  claude_agents: m.main_machine_new_claude_agents,
  claude_hooks: m.main_machine_new_claude_hooks,
  claude_plugins: m.main_machine_new_claude_plugins,
  claude_mcp: m.main_machine_new_claude_mcp,
  claude_env: m.main_machine_new_claude_env,
  claude_settings: m.main_machine_new_claude_settings,
  codex: m.main_machine_new_codex,
  engines: m.main_machine_new_engines,
  api_keys: m.main_machine_new_api_keys,
  hangar_prefs: m.main_machine_new_hangar_prefs,
  hangar_settings: m.main_machine_new_hangar_settings,
};

/** No script diferente, o `detail` é o caminho dele, e não a resposta de um programa. */
const detailText = (code: string | undefined, detail: string): string =>
  (code === 'config_sync_script_differs' ? m.main_machine_failure_script : m.main_machine_failure_detail)({ detail });

/** O envio de uma entrada, visto em todas as máquinas; `null`: ninguém mandou. Serve também depois que a diferença já saiu da lista. */
export function mainMachineSync(servers: readonly Server[], reads: MainMachineReads, entry: string): DifferenceSync | null {
  return syncIn(machinesOf(servers, reads), entry);
}

function syncIn(machines: readonly Machine[], entry: string): DifferenceSync | null {
  // Terminado numa máquina que ainda a vê diferente: é um envio antigo.
  const found = machines.flatMap(({ server, view }) => (view?.syncs ?? [])
    .filter((sync) => sync.entry === entry && (sync.state !== 'done' || !view?.differences.some((one) => one.entry === entry)))
    .map((sync) => ({ server, sync, leads: view?.choice?.main === view?.machine })));
  if (!found.length) return null;
  const failed = found.filter(({ sync }) => sync.state === 'failed');
  // A ordem que a principal recusou volta como falha também de quem a mandou.
  const refused = new Set(failed.filter(({ leads }) => leads).map(({ sync }) => sync.id));
  const failures = failed.filter(({ leads, sync }) => leads || !refused.has(sync.id)).map(({ server, sync }) => ({
    ...failureOf(server, mainMachineTapText(sync.code ?? '')), ...(sync.detail ? { detail: detailText(sync.code, sync.detail) } : {}),
  }));
  return { failures, state: found.some(({ sync }) => sync.state === 'sending') ? 'sending' : failures.length ? 'failed' : 'done' };
}

/** Só tem um caminho além de apagar, o primeiro da lista. O apagado numa máquina sempre espera a escolha. */
export function isSimpleDifference({ kind, options }: MainMachineDifference): boolean {
  return options.filter(({ keep }) => keep !== 'delete').length === 1 && (kind !== 'gone' || options.length === 1);
}

/** Só falta em alguma: vai em "Deixar todas iguais" pela primeira opção. As outras esperam a pessoa escolher. */
export const isMissingDifference = ({ options }: MainMachineDifference): boolean => !!options[0]?.missing;

export const DIFFERENCE_GROUPS = ['keys', 'skills', 'plugins', 'agents', 'other'] as const;
export type DifferenceGroup = (typeof DIFFERENCE_GROUPS)[number];
const GROUP_OF: Record<string, DifferenceGroup> = { api_keys: 'keys', claude_skills: 'skills', claude_plugins: 'plugins', claude_agents: 'agents' };
const GROUP_TEXT: Record<DifferenceGroup, () => string> = {
  keys: m.main_machine_group_keys, skills: m.main_machine_group_skills, plugins: m.main_machine_group_plugins, agents: m.main_machine_group_agents, other: m.main_machine_group_other,
};
export const differenceGroup = (item: string): DifferenceGroup => own(GROUP_OF, item) ?? 'other';
export const differenceGroupText = (group: DifferenceGroup): string => GROUP_TEXT[group]();

/** As máquinas que têm o que falta em outras; `main` é o nome da principal. */
export function missingSources(differences: readonly MainMachineDifference[], main: string): string {
  const names = differences.flatMap(({ options: [first], machines }) =>
    (first?.keep === 'main' ? [main] : machines.filter((one) => one.kind === 'only_here').map((one) => one.name)));
  return joinList([...new Set(names)].sort());
}

type Found = MachineDifference & { canDelete: boolean; version: string | null };

/** Quem tem o mesmo conteúdo é uma versão só; sem `version`, cada máquina é a sua. */
function versionsOf(holders: readonly Found[]): Found[][] {
  const versions: Found[][] = [];
  for (const one of holders) {
    const same = one.version ? versions.find(([first]) => first.version === one.version) : undefined;
    if (same) same.push(one); else versions.push([one]);
  }
  return versions;
}

function merged(entry: string, name: string | undefined, found: Found[], main: string, sync: DifferenceSync | null): MainMachineDifference {
  const of = (...kinds: DifferenceKind[]) => found.filter((one) => kinds.includes(one.kind));
  const gone = of('gone_here', 'gone_main');
  const kind = gone.length ? 'gone' : of('changed').length || (of('only_here').length && of('only_main').length) ? 'changed' : 'new';
  const inMain = of('only_main', 'changed', 'gone_here')[0];
  const holders = of('only_here', 'changed', 'gone_main');
  // Apagada numa, o que resta para manter é a da principal, se ela ainda a tem.
  const versions = kind === 'gone' && inMain ? [] : versionsOf(holders);
  const single = versions.length + (inMain ? 1 : 0) === 1;
  const missing = kind === 'new' && single;
  const text = (keep: 'here' | 'main', machine: string) => kind === 'gone' && keep === 'main' ? m.main_machine_bring_back()
    : !single ? m.main_machine_version_of({ machine }) : kind === 'gone' ? m.main_machine_keep() : m.main_machine_sync();
  // Existe num lado e falta no outro: a que só mudou não se apaga por aqui.
  const deletable = found.find((one) => one.canDelete && one.kind !== 'changed');
  const options: DifferenceOption[] = [
    ...(inMain ? [{ keep: 'main' as const, server: inMain.server, text: text('main', main), missing }] : []),
    ...versions.map((same) => ({ keep: 'here' as const, server: same[0].server, text: text('here', joinList(same.map((one) => one.name))), missing })),
    ...(deletable ? [{ keep: 'delete' as const, server: deletable.server, text: m.main_machine_delete_all(), missing: false }] : []),
  ];
  const label = mainMachineEntryName(entry, name);
  const item = itemOf(entry);
  const where = joinList(kind === 'gone' ? [...of('gone_here').map((one) => one.name), ...(of('gone_main').length ? [main] : [])]
    : inMain ? [main] : holders.map((one) => one.name));
  const [title, detail] = kind === 'gone' ? [m.main_machine_gone_title({ machine: where }), m.main_machine_gone_detail()]
    : kind === 'changed' ? [m.main_machine_changed_title({ name: label }), m.main_machine_changed_detail()]
      : [(own(NEW, item) ?? m.main_machine_new_other)({ machine: where }), m.main_machine_only_in({ machine: where })];
  return { entry, item, name: label, kind, title, detail, options, sync, machines: found.map(({ server, name: machine, kind: how }) => ({ server, name: machine, kind: how })) };
}

/** O nome da principal no app; fora da lista do app, o identificador dela. */
function mainName(machines: Machine[], choice: MainChoice): string {
  return machines.find((machine) => machine.id === choice.main)?.server.label ?? choice.main;
}

/** Uma linha por entrada, juntando as máquinas que a veem diferente da principal. */
export function mainMachineDifferences(servers: readonly Server[], reads: MainMachineReads): MainMachineDifference[] {
  const choice = currentMainChoice(servers, reads, null);
  if (!choice) return [];
  const machines = machinesOf(servers, reads);
  const entries = new Map<string, { name?: string; found: Found[] }>();
  for (const { server, view } of machines) {
    for (const { entry, name, kind, canDelete, version } of view?.differences ?? []) {
      const row: { name?: string; found: Found[] } = entries.get(entry) ?? { found: [] };
      row.name ??= name;
      row.found.push({ server: server.id, name: server.label, kind, canDelete, version });
      entries.set(entry, row);
    }
  }
  return [...entries].sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([entry, { name, found }]) => merged(entry, name, found, mainName(machines, choice), syncIn(machines, entry)));
}

/** "Skills só vão para as outras quando você manda." */
export function mainMachineManualText(item: string): string {
  return item === 'claude_skills' ? m.main_machine_manual_skills() : m.main_machine_manual_other();
}

export interface MainMachineConflict { server: string; entry: string; at: number; text: string; backup: string }

const CONFLICTS: Record<string, (p: { name: string; machine: string }) => string> = {
  first: m.main_machine_conflict_first,
  release: m.main_machine_conflict_release,
  delete: m.main_machine_conflict_delete,
};

/** O que foi trocado ou apagado numa máquina sem ela ter mandado, até o "Entendi". */
export function mainMachineConflicts(servers: readonly Server[], reads: MainMachineReads): MainMachineConflict[] {
  return machinesOf(servers, reads).flatMap(({ server, view }) => (view?.conflicts ?? []).map(({ entry, name: given, at, backup, reason }) => {
    const name = mainMachineEntryName(entry, given);
    const machine = server.label;
    return { server: server.id, entry, at, text: (own(CONFLICTS, reason) ?? m.main_machine_conflict)({ name, machine }),
      backup: backup ? m.main_machine_conflict_backup({ machine, path: backup }) : '' };
  }));
}

/** Cada entrada que não foi, com a máquina e o motivo. */
export function mainMachineFailures(servers: readonly Server[], reads: MainMachineReads): (MachineFailure & { entry: string; label: string })[] {
  return machinesOf(servers, reads).flatMap(({ server, view }) => (view?.failures ?? [])
    .map(({ entry, name, code }) => ({ ...failureOf(server, mainMachineCodeText(code)), entry, label: mainMachineEntryName(entry, name) })));
}

// ---- Toques ----

/** O que cada máquina respondeu, para juntar às leituras, e as que não aceitaram. */
export interface MainMachineReply { reads: MainMachineReads; failed: MachineFailure[] }

async function toEach<T>(servers: readonly Server[], picks: readonly (T & { server: string })[],
  ask: (server: Server, picks: T[]) => Promise<MainMachineRead | null>): Promise<MainMachineReply> {
  const reads: Record<string, MainMachineRead> = {};
  const failed: MachineFailure[] = [];
  await Promise.all(servers.map(async (server) => {
    const mine = picks.filter((pick) => pick.server === server.id);
    if (!mine.length) return;
    try {
      const read = await ask(server, mine);
      if (read) reads[server.id] = read;
    } catch (error) { failed.push(failureOf(server, reasonOf(error, mainMachineTapText))); }
  }));
  return { reads, failed };
}

/** "Sincronizar", "Apagar em todas", "Trazer de volta", "Manter": uma ou várias. O andamento sai em `mainMachineSync`. */
export async function syncDifferences(servers: readonly Server[], picks: readonly { entry: string; option: DifferenceOption }[]): Promise<MainMachineReply> {
  // A cópia do que falta tem rota própria: um Hangar anterior a recusa, em vez de trocar o que já existe.
  const [copied, chosen] = await Promise.all([true, false].map((missing) => toEach(servers,
    picks.filter(({ option }) => option.missing === missing).map(({ entry, option }) => ({ entry, keep: option.keep, server: option.server })), async (server, mine) => {
      await request(server, missing ? '/differences/copy' : '/differences/sync', send('POST', { entries: mine.map(({ entry, keep }) => ({ entry, keep })) }));
      // A releitura já traz o envio andando; se ela falhar, a volta seguinte da tela mostra.
      const read = await readMainMachine(server);
      return read.state === 'ok' ? read : null;
    })));
  return { reads: { ...copied.reads, ...chosen.reads }, failed: [...copied.failed, ...chosen.failed] };
}

/** "Deixar como está": vale em cada máquina que vê a diferença, até um dos lados mudar. */
export function leaveDifferences(servers: readonly Server[], differences: readonly MainMachineDifference[]): Promise<MainMachineReply> {
  return toEach(servers, differences.flatMap(({ entry, machines }) => machines.map(({ server }) => ({ entry, server }))),
    async (server, mine) => ({ state: 'ok', view: await call(server, '/differences/ignore', send('POST', { entries: mine.map(({ entry }) => entry) })) }));
}

/** "Entendi": o conflito novo que chegou depois da leitura continua na tela. */
export function acknowledgeConflicts(servers: readonly Server[], conflicts: readonly MainMachineConflict[]): Promise<MainMachineReply> {
  return toEach(servers, conflicts, async (server, mine) => ({ state: 'ok', view: await call(server, '/conflicts/seen', send('POST', { seen: mine.map(({ entry, at }) => ({ entry, at })) })) }));
}
