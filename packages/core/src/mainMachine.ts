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
  /** `reason`: `both`, `first`, `release` ou `delete`. `returned`: voltou depois de apagado; `source` vazio quando não se sabe quem o traz. */
  conflicts: (EntryRow & { at: number; backup: string; reason: string; returned?: { source: string } })[];
  /** `about`: o que ela faz, no idioma de quem a escreveu. `version` igual em duas máquinas: o mesmo conteúdo. `null`: não existe nela, ou o servidor não disse.
   *  `mainVersion`: a da principal na mesma comparação. */
  differences: (EntryRow & { kind: DifferenceKind; canDelete: boolean; version: string | null; mainVersion: string | null; about?: string })[];
  syncs: { id: string; entry: string; state: 'sending' | 'done' | 'failed'; code?: string; detail?: string }[];
  /** Já se comparou com a principal desde que o servidor subiu. Antes disso, lista vazia não quer dizer tudo igual. */
  compared: boolean;
  /** O Hangar dela sabe desfazer uma confirmação. */
  canUndo: boolean;
  /** Ela traz da principal só para si. */
  sends: boolean;
  /** As entradas em "Deixar como está": não são diferença, e também não estão iguais. */
  kept: string[];
  /** Do mais novo ao mais velho. */
  batches: BatchRow[];
}

/** O que uma máquina fez, ou desfez, de tudo o que saiu de uma confirmação. */
export interface BatchRow {
  id: string;
  at: number;
  state: 'applied' | 'undoing' | 'undone' | 'partial';
  failures: (EntryRow & { code: string; detail?: string })[];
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
const BATCH_STATES: readonly unknown[] = ['applied', 'undoing', 'undone', 'partial'];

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

function batchRows(value: unknown): BatchRow[] {
  return (Array.isArray(value) ? value : []).flatMap((row: unknown) => object(row) && typeof row.id === 'string' && typeof row.at === 'number' && BATCH_STATES.includes(row.state)
    ? [{ id: row.id, at: row.at, state: row.state as BatchRow['state'], failures: rows(row.failures, (one) => typeof one.code === 'string'
      ? { ...named(one), code: one.code, ...(typeof one.detail === 'string' ? { detail: one.detail } : {}) } : null) }] : []);
}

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
        reason: typeof row.reason === 'string' ? row.reason : 'both',
        ...(row.returned === true ? { returned: { source: typeof row.source === 'string' ? row.source : '' } } : {}) } : null),
    differences: rows(data.differences, (row) => KINDS.includes(row.kind)
      ? { ...named(row), kind: row.kind as DifferenceKind, canDelete: row.can_delete === true, version: typeof row.version === 'string' ? row.version : null,
        mainVersion: typeof row.main_version === 'string' ? row.main_version : null,
        ...(typeof row.about === 'string' && row.about ? { about: row.about } : {}) } : null),
    syncs: rows(data.syncs, (row) => typeof row.id === 'string' && (row.state === 'sending' || row.state === 'done' || row.state === 'failed')
      ? { id: row.id, entry: row.entry as string, state: row.state, ...(typeof row.code === 'string' ? { code: row.code } : {}),
        ...(typeof row.detail === 'string' ? { detail: row.detail } : {}) } : null),
    compared: data.compared !== false,
    canUndo: data.can_undo === true,
    sends: data.sends === true,
    kept: Array.isArray(data.kept) ? data.kept.filter((entry): entry is string => typeof entry === 'string') : [],
    batches: batchRows(data.batches),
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
  main_machine_batch_undone: m.main_machine_decide_already_undone,
  main_machine_undo_expired: m.main_machine_decide_undo_expired,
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
  config_sync_marketplace_login: m.main_machine_err_git_login,
  config_sync_marketplace_key: m.main_machine_err_git_key,
  main_machine_git_login_missing: m.main_machine_err_git_missing,
  main_machine_git_login_temporary: m.main_machine_err_git_temporary,
  main_machine_git_login_not_kept: m.main_machine_err_git_not_kept,
  main_machine_git_login_unavailable: m.main_machine_err_git_unavailable,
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

/** Ninguém do outro lado respondeu ao pedido: vale tentar de novo. */
export const machineUnanswered = (error: unknown): boolean => unproven(error) || gatewayDown(error) || isNoResponse(error);

/** O motivo de um pedido recusado, em frase. */
export const mainMachineRequestError = (error: unknown): string => reasonOf(error, mainMachineTapText);

function reasonOf(error: unknown, codeText: (code: string) => string = mainMachineCodeText): string {
  const { status, code } = errorFields(error);
  if (typeof code === 'string' && own(CODES, code)) return codeText(code);
  if (status === 401 || status === 403) return m.main_machine_refused();
  if (isMissingRoute(error)) return m.main_machine_outdated();
  if (machineUnanswered(error)) return m.main_machine_err_no_answer();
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

export async function mainMachineRequest(server: Server, path: string, init?: RequestInit, ms = init ? WRITE_MS : READ_MS): Promise<unknown> {
  try { return await apiFetchForServer<unknown>(server, `/api/main-machine${path}`, init, ms, true); }
  catch (error) {
    if (errorFields(error).status !== undefined || error instanceof SyntaxError) throw error;
    // O prazo estourado chega com um texto fixo, fora do idioma do app.
    throw new Error(m.main_machine_err_no_answer(), { cause: error });
  }
}

async function call(server: Server, path: string, init?: RequestInit): Promise<MainMachineView> {
  const view = parseMainMachine(await mainMachineRequest(server, path, init));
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

/** Por onde entra o que fala com uma máquina só, como os apps de fora. `choose`: há várias e nenhuma escolhida. `missing`: a principal
 *  não está na lista deste app. `off`: a máquina certa não responde. */
export type MainMachineHost = { state: 'reading' | 'choose' | 'missing' } | { state: 'ready' | 'off'; server: Server };
export function mainMachineHost(servers: readonly Server[], reads: MainMachineReads, remembered: MainChoice | null): MainMachineHost {
  const machines = machinesOf(servers, reads);
  const choice = currentMainChoice(servers, reads, remembered);
  const host = machines.length === 1 ? machines[0] : choice && machines.find((machine) => machine.id === choice.main);
  if (host) return { state: host.read?.state === 'offline' ? 'off' : 'ready', server: host.server };
  // Quem ainda não respondeu pode ser a principal, ou saber qual é.
  if (machines.some((machine) => !machine.read)) return { state: 'reading' };
  return { state: choice ? 'missing' : 'choose' };
}

/** As outras máquinas da pessoa. `null` enquanto alguma não respondeu; a sem identificador fica de fora, porque pode ser outro endereço da
 *  própria `host`. */
export function otherMachines(servers: readonly Server[], reads: MainMachineReads, host: Server | null): Server[] | null {
  const machines = machinesOf(servers, reads);
  if (machines.length > 1 && machines.some((machine) => !machine.read)) return null;
  return machines.filter((machine) => machine.server.id !== host?.id && machine.id !== '').map((machine) => machine.server);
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

/** `registerPeer` sem ninguém ter pedido: quem a pessoa tirou de `server` continua fora, sem ser falha. */
async function registerAlone(server: Server, id: string, url: string, token: string, signal: AbortSignal): Promise<void> {
  try { await registerPeer(server, id, url, token, signal, true); }
  catch (error) { if (errorFields(error).code !== 'peers_removed') throw error; }
}

/** Liga `machine` à principal onde falta. A ligação que já existe não se regrava: trocar o endereço dela derruba a rota do Connect.
 *  Sem a senha da principal neste aparelho nada é gravado, e a máquina aparece como "Falta ligar". */
async function link(main: Server, choice: MainChoice, machine: Machine, mainPeers: MachinePeer[] | null, signal: AbortSignal, auto: boolean): Promise<void> {
  const register = auto ? registerAlone : registerPeer;
  const view = machine.view;
  const linked = (view?.choice?.main === choice.main && view.mainKnown)
    || (await readMachinePeers(machine.server, signal)).some((peer) => peer.id === choice.main);
  const secret = peerSecret(main);
  if (!linked && secret) await register(machine.server, choice.main, await ownerAddress(main, signal), secret, signal);
  const back = peerSecret(machine.server);
  if (!mainPeers || !back || mainPeers.some((peer) => peer.id === machine.id)) return;
  try { await register(main, machine.id, await ownerAddress(machine.server, signal), back, signal); }
  catch (error) { backLinkFailed(main, error); }
}

async function deliver(servers: readonly Server[], reads: MainMachineReads, choice: MainChoice, auto: boolean): Promise<MainMachineOutcome> {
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
      try { await link(main.server, choice, machine, mainPeers, signal, auto); } catch (error) { reason = reasonOf(error); }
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
  return deliver(servers, { ...reads, [target.server.id]: { state: 'ok', view } }, view.choice, false);
}

/** Quem chegou depois: a que responde sem a escolha, com uma mais velha ou sem ligação com a principal recebe as duas, sem perguntar.
 *  Ao abrir o app e ao adicionar máquina. `null`: ainda não há escolha. */
export async function settleMainMachine(servers: readonly Server[], reads: MainMachineReads, remembered: MainChoice | null): Promise<MainMachineOutcome | null> {
  const choice = currentMainChoice(servers, reads, remembered);
  return choice && deliver(servers, reads, choice, true);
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
  return { state: states.includes('waiting') || !view.compared ? 'waiting' : 'done', reason: '' };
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

// ---- Diferenças ----

export interface MachineDifference { server: string; name: string; kind: DifferenceKind; canDelete: boolean; version: string | null; mainVersion: string | null }
export interface MainMachineDifference {
  entry: string;
  /** O item da configuração (`claude_skills`, …): agrupa a lista. */
  item: string;
  name: string;
  /** O que ela faz; vazio quando ninguém disse. */
  about: string;
  kind: 'new' | 'changed' | 'gone';
  machines: MachineDifference[];
  sync: DifferenceSync | null;
}
export interface DifferenceSync { state: 'sending' | 'done' | 'failed'; failures: MachineFailure[] }

/** Nestes códigos, o `detail` não é a resposta de um programa: é o caminho do script, ou o site sem login. */
const DETAIL_TEXT: Record<string, (params: { detail: string }) => string> = {
  config_sync_script_differs: m.main_machine_failure_script,
  config_sync_marketplace_login: m.main_machine_failure_site,
  config_sync_marketplace_key: m.main_machine_failure_site,
};
export const mainMachineDetailText = (code: string | undefined, detail: string): string => (own(DETAIL_TEXT, code ?? '') ?? m.main_machine_failure_detail)({ detail });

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
    ...failureOf(server, mainMachineTapText(sync.code ?? '')), ...(sync.detail ? { detail: mainMachineDetailText(sync.code, sync.detail) } : {}),
  }));
  return { failures, state: found.some(({ sync }) => sync.state === 'sending') ? 'sending' : failures.length ? 'failed' : 'done' };
}

export const DIFFERENCE_GROUPS = ['skills', 'plugins', 'agents', 'keys', 'other'] as const;
export type DifferenceGroup = (typeof DIFFERENCE_GROUPS)[number];
const GROUP_OF: Record<string, DifferenceGroup> = { api_keys: 'keys', claude_skills: 'skills', claude_plugins: 'plugins', claude_agents: 'agents' };
export const differenceGroup = (item: string): DifferenceGroup => own(GROUP_OF, item) ?? 'other';

function merged(entry: string, name: string | undefined, about: string, machines: MachineDifference[], sync: DifferenceSync | null): MainMachineDifference {
  const has = (...kinds: DifferenceKind[]) => machines.some((one) => kinds.includes(one.kind));
  const kind = has('gone_here', 'gone_main') ? 'gone' : has('changed') || (has('only_here') && has('only_main')) ? 'changed' : 'new';
  return { entry, item: itemOf(entry), name: mainMachineEntryName(entry, name), about, kind, machines, sync };
}

/** O nome da principal no app; fora da lista do app, o identificador dela. */
function mainName(machines: Machine[], choice: MainChoice): string {
  return machines.find((machine) => machine.id === choice.main)?.server.label ?? choice.main;
}

/** Uma linha por entrada, juntando as máquinas que a veem diferente da principal. */
export function mainMachineDifferences(servers: readonly Server[], reads: MainMachineReads): MainMachineDifference[] {
  if (!currentMainChoice(servers, reads, null)) return [];
  const machines = machinesOf(servers, reads);
  const entries = new Map<string, { name?: string; about?: string; found: MachineDifference[] }>();
  for (const { server, view } of machines) {
    for (const { entry, name, about, kind, canDelete, version, mainVersion } of view?.differences ?? []) {
      const row: { name?: string; about?: string; found: MachineDifference[] } = entries.get(entry) ?? { found: [] };
      row.name ??= name;
      row.about ??= about;
      row.found.push({ server: server.id, name: server.label, kind, canDelete, version, mainVersion });
      entries.set(entry, row);
    }
  }
  return [...entries].sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([entry, { name, about, found }]) => merged(entry, name, about ?? '', found, syncIn(machines, entry)));
}

// ---- Decidir o que fazer com elas ----

/** Os cartões, na ordem da tela: o que falta na principal por tipo, o que só ela tem e o que existe em mais de uma versão. */
export const DECISION_KINDS = [...DIFFERENCE_GROUPS, 'from_main', 'different'] as const;
export type DecisionKind = (typeof DECISION_KINDS)[number];
/** No cartão, `there` é a única outra versão de cada item; no item, ela leva o servidor que a tem. */
export type DecisionChoice = 'leave' | 'bring' | 'delete' | 'send' | 'main' | 'there' | `there:${string}`;
export interface DecisionItem {
  difference: MainMachineDifference;
  /** As versões fora da principal: a quem pedir cada uma, e os servidores e os nomes de quem a tem. */
  versions: { server: string; servers: string[]; machines: string[] }[];
  options: DecisionChoice[];
  /** O que vem marcado. */
  initial: DecisionChoice;
}
export interface DecisionCard { kind: DecisionKind; items: DecisionItem[]; machines: string[]; options: DecisionChoice[]; initial: DecisionChoice }
/** O que a pessoa tocou, por cartão e por entrada. */
export interface DecisionChoices { cards: Readonly<Partial<Record<DecisionKind, DecisionChoice>>>; items: Readonly<Record<string, DecisionChoice>> }
export const NO_CHOICES: DecisionChoices = { cards: {}, items: {} };

/** Quem tem o mesmo conteúdo é uma versão só; sem `version`, cada máquina é a sua. */
function versionsOf(holders: readonly MachineDifference[]): MachineDifference[][] {
  const versions: MachineDifference[][] = [];
  for (const one of holders) {
    const same = one.version ? versions.find(([first]) => first.version === one.version) : undefined;
    if (same) same.push(one); else versions.push([one]);
  }
  return versions;
}

const lacks = ({ kind }: MachineDifference): boolean => kind === 'only_main' || kind === 'gone_here';
const inMain = ({ machines }: MainMachineDifference): boolean => machines.some((one) => lacks(one) || one.kind === 'changed');
/** Sem repetir e em ordem de nome, igual nos dois apps. */
const holdersOf = (items: readonly DecisionItem[]): string[] => [...new Set(items.flatMap(({ versions }) => versions.flatMap(({ machines }) => machines)))].sort();

function decisionItem(difference: MainMachineDifference): { kind: DecisionKind; item: DecisionItem } {
  const { machines } = difference;
  const holders = machines.filter((one) => !lacks(one));
  const versions = versionsOf(holders).map((same) => ({ server: same[0].server, servers: same.map((one) => one.server), machines: same.map((one) => one.name) }));
  const known = inMain(difference);
  // Apagado numa e ainda na principal: só volta para lá se a pessoa mandar.
  if (machines.some(lacks) && (difference.kind === 'gone' || !holders.length)) {
    return { kind: 'from_main', item: { difference, versions, options: ['send', 'leave'], initial: difference.kind === 'gone' ? 'leave' : 'send' } };
  }
  if (known || versions.length > 1) {
    const there = versions.map(({ server }): DecisionChoice => `there:${server}`);
    return { kind: 'different', item: { difference, versions, options: [...(known ? ['main' as const] : []), ...there, 'leave'], initial: known ? 'main' : 'leave' } };
  }
  const erasable = machines.some((one) => one.canDelete);
  return { kind: differenceGroup(difference.item), item: { difference, versions, options: ['leave', 'bring', ...(erasable ? ['delete' as const] : [])], initial: 'leave' } };
}

/** `main`: o nome da principal. */
export function decisionCards(differences: readonly MainMachineDifference[], main: string): DecisionCard[] {
  const found = differences.map(decisionItem);
  return DECISION_KINDS.flatMap((kind): DecisionCard[] => {
    const items = found.filter((one) => one.kind === kind).map((one) => one.item);
    if (!items.length) return [];
    const some = (choice: DecisionChoice): DecisionChoice[] => (items.some(({ options }) => options.includes(choice)) ? [choice] : []);
    const options: DecisionChoice[] = kind === 'from_main' ? ['send', 'leave']
      : kind === 'different' ? [...some('main'), ...(items.every(({ versions }) => versions.length === 1) ? ['there' as const] : []), 'leave']
        : ['leave', 'bring', ...some('delete')];
    const machines = kind === 'from_main' ? [main]
      : [...(kind === 'different' && items.some(({ difference }) => inMain(difference)) ? [main] : []), ...holdersOf(items)];
    return [{ kind, items, machines, options, initial: items.find(({ initial }) => initial !== 'leave')?.initial ?? 'leave' }];
  });
}

/** O que está marcado no cartão. A escolha tocada que ele já não oferece deixa como está: a marcada de início pode copiar ou trocar. */
export function decisionPicked(card: DecisionCard, choices: DecisionChoices): DecisionChoice {
  const picked = choices.cards[card.kind];
  return !picked ? card.initial : card.options.includes(picked) ? picked : 'leave';
}

/** O que vale para o item: a escolha dele vence a do cartão. O que não aceita a do cartão fica como está. */
export function decisionOf(card: DecisionCard, item: DecisionItem, choices: DecisionChoices): DecisionChoice {
  const mine = own(choices.items, item.difference.entry);
  if (mine) {
    // A versão é a mesma em qualquer das máquinas que a têm, e a primeira da lista pode ter mudado.
    const version = item.versions.find(({ servers }) => servers.some((server) => mine === `there:${server}`));
    return item.options.find((option) => option === (version ? `there:${version.server}` : mine)) ?? 'leave';
  }
  if (!choices.cards[card.kind]) return item.initial;
  const all = decisionPicked(card, choices);
  return item.options.find((option) => option === all || (all === 'there' && option.startsWith('there:'))) ?? 'leave';
}

export const DECISION_EFFECTS = ['enter', 'remove', 'change', 'stay'] as const;
export type DecisionEffect = (typeof DECISION_EFFECTS)[number];
/** `machines`: de onde sai o que é apagado. */
export interface DecisionLine { effect: DecisionEffect; items: DecisionItem[]; machines: string[] }
const effectOf = (choice: DecisionChoice): DecisionEffect =>
  (choice === 'leave' ? 'stay' : choice === 'delete' ? 'remove' : choice === 'bring' || choice === 'send' ? 'enter' : 'change');

/** O que vai acontecer, uma linha por efeito. */
export function decisionSummary(cards: readonly DecisionCard[], choices: DecisionChoices): DecisionLine[] {
  return DECISION_EFFECTS.flatMap((effect) => {
    const items = cards.flatMap((card) => card.items.filter((item) => effectOf(decisionOf(card, item, choices)) === effect));
    return items.length ? [{ effect, items, machines: effect === 'remove' ? holdersOf(items) : [] }] : [];
  });
}

/** Um pedido a uma máquina; `path` é o fim da rota das diferenças. */
export type DecisionTask = SendTask | LeaveTask;
interface SendTask { server: string; path: 'copy' | 'sync'; entries: { entry: string; keep: DifferenceKeep }[] }
interface LeaveTask { server: string; path: 'ignore'; entries: string[] }

export function decisionTasks(cards: readonly DecisionCard[], choices: DecisionChoices): DecisionTask[] {
  const asked = new Map<string, SendTask>();
  const ignored = new Map<string, LeaveTask>();
  for (const card of cards) for (const item of card.items) {
    const { entry, machines } = item.difference;
    const choice = decisionOf(card, item, choices);
    if (choice === 'leave') {
      for (const { server } of machines) {
        const task: LeaveTask = ignored.get(server) ?? { server, path: 'ignore', entries: [] };
        task.entries.push(entry);
        ignored.set(server, task);
      }
      continue;
    }
    // A cópia do que falta tem rota própria: ela nunca troca o que já existe.
    const path = choice === 'bring' || choice === 'send' ? 'copy' : 'sync';
    const [keep, server]: [DifferenceKeep, string | undefined] = choice === 'bring' ? ['here', item.versions[0]?.server]
      : choice === 'send' ? ['main', machines.find(lacks)?.server]
        : choice === 'main' ? ['main', machines.find((one) => lacks(one) || one.kind === 'changed')?.server]
          : choice === 'delete' ? ['delete', machines.find((one) => one.canDelete)?.server] : ['here', choice.slice('there:'.length)];
    if (!server) continue;
    const task: SendTask = asked.get(`${path}:${server}`) ?? { server, path, entries: [] };
    task.entries.push({ entry, keep });
    asked.set(`${path}:${server}`, task);
  }
  const byServer = (a: DecisionTask, b: DecisionTask) => (a.server < b.server ? -1 : 1);
  const of = (path: 'copy' | 'sync') => [...asked.values()].filter((task) => task.path === path).sort(byServer);
  return [...of('copy'), ...of('sync'), ...[...ignored.values()].sort(byServer)];
}

const COUNT: Record<DifferenceGroup, [() => string, (p: { count: number }) => string]> = {
  skills: [m.main_machine_decide_skills_one, m.main_machine_decide_skills_many],
  plugins: [m.main_machine_decide_plugins_one, m.main_machine_decide_plugins_many],
  agents: [m.main_machine_decide_agents_one, m.main_machine_decide_agents_many],
  keys: [m.main_machine_decide_keys_one, m.main_machine_decide_keys_many],
  other: [m.main_machine_decide_other_one, m.main_machine_decide_other_many],
};
/** "2 skills". */
export const differenceCount = (group: DifferenceGroup, count: number): string => counted(COUNT[group], count);
const counted = ([one, many]: [() => string, (p: { count: number }) => string], count: number): string => (count === 1 ? one() : many({ count }));

/** "37 skills", "3 só em Notebook". */
export function decisionCardTitle({ kind, items }: DecisionCard, main: string): string {
  const count = items.length;
  if (kind === 'from_main') return count === 1 ? m.main_machine_decide_from_main_one({ main }) : m.main_machine_decide_from_main_many({ count, main });
  return counted(kind === 'different' ? [m.main_machine_decide_different_one, m.main_machine_decide_different_many] : COUNT[kind], count);
}

/** Onde está; vazio quando o título já diz. */
export const decisionCardWhere = ({ kind, machines }: DecisionCard): string => (kind === 'from_main' ? '' : m.main_machine_decide_where({ machines: joinList(machines) }));

/** O texto de uma escolha; `item` só para as escolhas dele. */
export function decisionChoiceText(kind: DecisionKind, choice: DecisionChoice, main: string, item?: DecisionItem): string {
  switch (choice) {
    case 'leave': return kind === 'from_main' ? m.main_machine_decide_stay() : kind === 'different' ? m.main_machine_decide_each() : m.main_machine_decide_leave();
    case 'bring': return m.main_machine_decide_bring();
    case 'delete': return m.main_machine_decide_delete();
    case 'send': return m.main_machine_decide_send();
    case 'main': return m.main_machine_decide_use({ machine: main });
    case 'there': return m.main_machine_decide_use_there();
    default: {
      const version = item?.versions.find(({ server }) => choice === `there:${server}`);
      return version ? m.main_machine_decide_use({ machine: joinList(version.machines) }) : m.main_machine_decide_use_there();
    }
  }
}

/** A linha embaixo das escolhas: o que a marcada faz, ou a conta quando nem todos os itens vão pelo mesmo caminho. */
export function decisionHint(card: DecisionCard, choices: DecisionChoices, main: string): string {
  const picked = decisionPicked(card, choices);
  const lines = decisionSummary([card], choices);
  const counts = lines.map((line) => `${decisionLineTitle(line, false)}.`).join(' ');
  const cardOnly = { ...choices, items: {} };
  if (card.items.some((item) => decisionOf(card, item, choices) !== decisionOf(card, item, cardOnly))) return `${m.main_machine_decide_mixed()} ${counts}`;
  const machines = joinList(card.machines);
  if (picked === 'delete') {
    const kept = lines.find((line) => line.effect === 'stay')?.items.length ?? 0;
    return [m.main_machine_decide_delete_hint({ machines }), ...(kept ? [counted([m.main_machine_decide_cannot_delete_one, m.main_machine_decide_cannot_delete_many], kept)] : [])].join(' ');
  }
  if (lines.length > 1) return counts;
  switch (picked) {
    case 'bring': return m.main_machine_decide_bring_hint({ main });
    case 'send': return m.main_machine_decide_send_hint();
    case 'main': return m.main_machine_decide_use_hint({ machine: main });
    case 'leave': return card.kind === 'from_main' ? m.main_machine_decide_stay_hint({ main })
      : card.kind === 'different' ? m.main_machine_decide_each_hint() : m.main_machine_decide_leave_hint({ machines });
    default: return m.main_machine_decide_use_hint({ machine: joinList(holdersOf(card.items)) });
  }
}

const LINE: Record<DecisionEffect, { will: [(p: { machines: string }) => string, (p: { count: number; machines: string }) => string]; did: [(p: { machines: string }) => string, (p: { count: number; machines: string }) => string] }> = {
  enter: { will: [() => m.main_machine_decide_will_enter_one(), m.main_machine_decide_will_enter_many], did: [() => m.main_machine_decide_did_enter_one(), m.main_machine_decide_did_enter_many] },
  remove: { will: [m.main_machine_decide_will_leave_one, m.main_machine_decide_will_leave_many], did: [m.main_machine_decide_did_leave_one, m.main_machine_decide_did_leave_many] },
  change: { will: [() => m.main_machine_decide_will_change_one(), m.main_machine_decide_will_change_many], did: [() => m.main_machine_decide_did_change_one(), m.main_machine_decide_did_change_many] },
  stay: { will: [() => m.main_machine_decide_will_stay_one(), m.main_machine_decide_will_stay_many], did: [() => m.main_machine_decide_did_stay_one(), m.main_machine_decide_did_stay_many] },
};

export function decisionLineTitle({ effect, items, machines }: DecisionLine, done: boolean): string {
  const [one, many] = LINE[effect][done ? 'did' : 'will'];
  const where = { machines: joinList(machines) };
  return items.length === 1 ? one(where) : many({ count: items.length, ...where });
}

/** Até quantos a linha chama pelo nome; acima disto, conta por tipo. */
const NAMED = 3;

export function decisionLineDetail({ effect, items }: DecisionLine): string {
  const names = joinList(items.length <= NAMED ? items.map(({ difference }) => difference.name) : DIFFERENCE_GROUPS.flatMap((group) => {
    const count = items.filter(({ difference }) => differenceGroup(difference.item) === group).length;
    return count ? [counted(COUNT[group], count)] : [];
  }));
  return effect === 'enter' ? names : effect === 'stay' ? m.main_machine_decide_nothing_changes({ names }) : m.main_machine_decide_copy_kept({ names });
}

export interface MainMachineConflict { server: string; entry: string; at: number; text: string; backup: string }

const CONFLICTS: Record<string, (p: { name: string; machine: string }) => string> = {
  first: m.main_machine_conflict_first,
  release: m.main_machine_conflict_release,
  delete: m.main_machine_conflict_delete,
};

/** O que foi trocado ou apagado numa máquina sem ela ter mandado, até o "Entendi". */
export function mainMachineConflicts(servers: readonly Server[], reads: MainMachineReads): MainMachineConflict[] {
  return machinesOf(servers, reads).flatMap(({ server, view }) => (view?.conflicts ?? []).map(({ entry, name: given, at, backup, reason, returned }) => {
    const name = mainMachineEntryName(entry, given);
    const machine = server.label;
    const text = returned?.source ? m.main_machine_conflict_returned_by({ name, machine, path: returned.source })
      : (returned ? m.main_machine_conflict_returned : own(CONFLICTS, reason) ?? m.main_machine_conflict)({ name, machine });
    return { server: server.id, entry, at, text,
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

/** Todas ao mesmo tempo, cada uma só com o que é dela. */
async function toEach<T extends { server: string }>(servers: readonly Server[], picks: readonly T[], ask: (server: Server, mine: T[]) => Promise<void>): Promise<void> {
  await Promise.all(servers.map(async (server) => {
    const mine = picks.filter((pick) => pick.server === server.id);
    if (mine.length) await ask(server, mine);
  }));
}

/** Só letras e números, até 32: é o nome da pasta que cada máquina guarda. */
export const newDecisionBatch = (): string => `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 14)}`;

export interface DecisionReply { reads: MainMachineReads; failed: (MachineFailure & { entries: string[] })[] }

interface DecisionPost { path: DecisionTask['path']; entries: (string | (SendTask['entries'][number] & { missing?: true; version?: string; main_version?: string }))[] }

/** Com lote, cópia e troca vão num pedido só, cada entrada com as versões que a pessoa viu, na máquina e na principal: a que mudou
 *  depois é recusada. */
function joinedPosts(server: string, tasks: readonly DecisionTask[], cards: readonly DecisionCard[]): DecisionPost[] {
  const seen = new Map(cards.flatMap(({ items }) => items).map(({ difference }) => [difference.entry, difference.machines.find((one) => one.server === server)]));
  const entries = tasks.flatMap((task) => (task.path === 'ignore' ? [] : task.entries.map((one) => {
    const shown = seen.get(one.entry);
    return { ...one, ...(task.path === 'copy' ? { missing: true as const } : {}), ...(shown?.version ? { version: shown.version } : {}),
      ...(shown?.mainVersion ? { main_version: shown.mainVersion } : {}) };
  })));
  return [...(entries.length ? [{ path: 'sync' as const, entries }] : []), ...tasks.filter((task) => task.path === 'ignore')];
}

/** Manda tudo de uma confirmação; o andamento sai em `mainMachineSync`. Sem `batch`, não dá para desfazer. `cards`: os que a pessoa confirmou. */
export async function sendDecision(servers: readonly Server[], tasks: readonly DecisionTask[], batch: string | null, cards: readonly DecisionCard[]): Promise<DecisionReply> {
  const reads: Record<string, MainMachineRead> = {};
  const failed: DecisionReply['failed'] = [];
  await toEach(servers, tasks, async (server, mine) => {
    const posts: readonly DecisionPost[] = batch ? joinedPosts(server.id, mine, cards) : mine;
    await Promise.all(posts.map(async ({ path, entries }) => {
      try { await mainMachineRequest(server, `/differences/${path}`, send('POST', { entries, ...(batch ? { batch } : {}) })); }
      catch (error) { failed.push({ ...failureOf(server, reasonOf(error, mainMachineTapText)), entries: entries.map((one) => (typeof one === 'string' ? one : one.entry)) }); }
    }));
    // A releitura já traz o envio andando; se ela falhar, a volta seguinte da tela mostra.
    const read = await readMainMachine(server);
    if (read.state === 'ok') reads[server.id] = read;
  });
  return { reads, failed };
}

/** A principal e as que recebem dela. */
function involved(servers: readonly Server[], reads: MainMachineReads): { main: Machine | undefined; name: string; machines: Machine[] } | null {
  const choice = currentMainChoice(servers, reads, null);
  if (!choice) return null;
  const all = machinesOf(servers, reads);
  return { main: all.find((machine) => machine.id === choice.main), name: mainName(all, choice), machines: all.filter((machine) => !machine.id || !choice.apart.includes(machine.id)) };
}

/** O nome da principal; vazio enquanto ninguém escolheu. */
export const mainMachineName = (servers: readonly Server[], reads: MainMachineReads): string => involved(servers, reads)?.name ?? '';

/** As ligadas que não sabem desfazer. Com alguma, a confirmação vai sem lote. A desligada não conta. */
export function mainMachineCannotUndo(servers: readonly Server[], reads: MainMachineReads): string[] {
  return (involved(servers, reads)?.machines ?? []).filter(({ view }) => view && !view.canUndo).map(({ server }) => server.label);
}

export interface MainMachineBatch {
  id: string;
  at: number;
  state: BatchRow['state'];
  /** Desligadas: desfazem quando ligarem. */
  later: string[];
  /** Ligadas que ainda não desfizeram. */
  waiting: string[];
  /** Pedir o Desfazer muda alguma coisa: ainda não foi pedido, ou parte falhou por um motivo que passa. */
  undoable: boolean;
  /** Os servidores com falha que passa: são eles que tentam de novo. */
  retry: string[];
  failures: (MachineFailure & { entry: string; label: string })[];
}

/** Falhas do Desfazer que outra tentativa não resolve. */
const FINAL_UNDO = ['config_sync_item_changed', 'main_machine_undo_expired'];

/** Uma confirmação vista em todas as máquinas; sem `id`, a última. `null`: a principal não a guarda mais, ou não dá para desfazer.
 *  `again`: os servidores que vão tentar de novo e ainda mostram a falha da vez anterior. */
export function mainMachineBatch(servers: readonly Server[], reads: MainMachineReads, id?: string, again: readonly string[] = []): MainMachineBatch | null {
  const seen = involved(servers, reads);
  const batch = seen?.main?.view?.batches.find((one) => id === undefined || one.id === id);
  if (!seen || !batch || mainMachineCannotUndo(servers, reads).length) return null;
  const { machines } = seen;
  const { at } = batch;
  if (batch.state === 'applied') return { id: batch.id, at, state: 'applied', later: [], waiting: [], undoable: true, retry: [], failures: [] };
  const found = machines.flatMap(({ server, view }) => (view?.batches ?? []).filter((one) => one.id === batch.id).map((one) => ({ server, one })));
  const retry = found.filter(({ one }) => one.failures.some(({ code }) => !FINAL_UNDO.includes(code))).map(({ server }) => server.id);
  // Quem já não mostra a falha respondeu, mesmo que a leitura em que mudou tenha se perdido.
  const stalled = retry.filter((server) => again.includes(server));
  const failures = found.filter(({ server }) => !stalled.includes(server.id)).flatMap(({ server, one }) => one.failures.map(({ entry, name, code, detail }) => ({
    ...failureOf(server, code === 'config_sync_item_changed' ? m.main_machine_decide_undo_changed() : mainMachineTapText(code)), ...(detail ? { detail: mainMachineDetailText(code, detail) } : {}), entry, label: mainMachineEntryName(entry, name),
  })));
  const waiting = found.filter(({ server, one }) => stalled.includes(server.id) || one.state === 'applied' || one.state === 'undoing').map(({ server }) => server.label);
  const state = waiting.length ? 'undoing'
    : failures.length || found.some(({ one }) => one.state === 'partial') ? 'partial' : 'undone';
  return {
    id: batch.id, at, state, failures, waiting, retry, undoable: retry.length > 0,
    later: machines.filter(({ read }) => read?.state === 'offline').map(({ server }) => server.label),
  };
}

/** "Desfazer": quem manda é a principal; as outras desfazem na volta seguinte de cada uma. */
export async function undoMainMachine(servers: readonly Server[], reads: MainMachineReads, batch: string): Promise<{ reads: MainMachineReads; error: string }> {
  const seen = involved(servers, reads);
  const main = seen?.main;
  const failed = m.main_machine_decide_undo_failed({ main: seen?.name ?? '' });
  if (!main) return { reads: {}, error: failed };
  try { return { reads: { [main.server.id]: { state: 'ok', view: await call(main.server, '/undo', send('POST', { batch })) } }, error: '' }; }
  catch (error) {
    const { code } = errorFields(error);
    return { reads: {}, error: typeof code === 'string' && own(CODES, code) ? `${failed} ${mainMachineTapText(code)}` : failed };
  }
}

/** "Entendi": o conflito novo que chegou depois da leitura continua na tela. */
export async function acknowledgeConflicts(servers: readonly Server[], conflicts: readonly MainMachineConflict[]): Promise<MainMachineReply> {
  const reads: Record<string, MainMachineRead> = {};
  const failed: MachineFailure[] = [];
  await toEach(servers, conflicts, async (server, mine) => {
    try { reads[server.id] = { state: 'ok', view: await call(server, '/conflicts/seen', send('POST', { seen: mine.map(({ entry, at }) => ({ entry, at })) })) }; }
    catch (error) { failed.push(failureOf(server, reasonOf(error, mainMachineTapText))); }
  });
  return { reads, failed };
}
