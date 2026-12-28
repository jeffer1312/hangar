import { create } from 'zustand';
import { Linking, Platform } from 'react-native';
import Constants from 'expo-constants';
import * as SecureStore from 'expo-secure-store';
import { accountEmail, accountSettings, addMachine, approveAccountDevice, askHelp as askServiceHelp, changeAccountPassword, changeEmail as changeAccountEmail, changeEmailByApple,
  confirmEmail as confirmAccountEmail, confirmLoginCode as confirmServiceLoginCode, confirmPasswordReset, CONNECT_SERVICE_URL, deleteAccount as deleteServiceAccount,
  denyAccountDevice, deviceStatus, endAccountSessions, finishAppleLink, finishAppleLogin, finishGoogleLink, finishGoogleLogin, installCode, listAccountDevices, listMachines, lookupName,
  intlLocale, normalizeGuestUser, registerDevice, registrarDiag, removeAccountMachine, requestDeletionCode as requestServiceDeletionCode, requestLoginCode,
  requestPasswordReset, revokeAccountDevice, setRequireApproval as setServiceRequireApproval, signInAnywhere as signInByName, signUp, startAppleDeletion, startAppleEmail, startAppleLink, startAppleLogin,
  startGoogleLink, startGoogleLogin, unlinkApple as unlinkServiceApple, unlinkGoogle as unlinkServiceGoogle, upgradeToDevice } from '@hangar/core';
import type { AccountDeletionProof, AccountDevice, AccountDeviceKey, AccountDeviceStatus, AccountEmail, AccountSession, AccountSettings, ConnectMachine, HelpTurn, Server, SignedIn } from '@hangar/core';
import { validInstallField, vouchAccountDevice } from '../machines/api';
import { syncCrypto } from '../login/syncCrypto';
import { ownServers, useServers } from '../../stores/servers';
import { prefs } from '../../stores/prefs';
import { requestAppleProof } from './appleLogin';
import { GOOGLE_REDIRECT, newGooglePair, openGoogleSession, savePendingGoogle, takePendingGoogle, type PendingGoogle } from './googleLogin';
import * as m from '@hangar/core/src/paraglide/messages';
import { getLocale } from '@hangar/core/src/paraglide/runtime';

export { CONNECT_SERVICE_URL };
const KEY = 'cp_connect_account_v1';
// Fora da chave da conta: sair e entrar de novo reaproveita o aparelho já liberado.
const DEVICE_KEY = 'cp_connect_device_v1';
const DEVICES_TIMEOUT_MS = 15_000;
// O que a pessoa tirou deste app, pelo endereço do computador, que já traz a conta: sobrevive a sair e entrar.
const REMOVED_KEY = 'cp_connect_removed_v1';
const NOTICE_SEEN_KEY = 'cp_connect_notice_seen_v1';
// Espera entre as tentativas de adicionar sozinho; a última se repete.
const ADD_RETRY_MS = [1, 5, 15, 60].map((minutes) => minutes * 60_000);
// Computador que recusa a credencial que acabou de dar não ganha outra a cada leitura.
const REENTER_AFTER_MS = 10 * 60_000;

export type ConnectAccount = AccountSession & { name: string };
/** Só a forma: quem decide se o e-mail vale é o serviço. */
export const looksLikeEmail = (value: string) => /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(value.trim());
/** `retryAt`: quando a falha tenta de novo sozinha; sem ele, só pelo toque. `fails`: falhas seguidas. */
export type MachineEntry = { phase: 'asking' | 'waiting' | 'failed'; error?: string; fails?: number; retryAt?: number };
export type ThisDevice = AccountDeviceKey & { status: AccountDeviceStatus };
export type DeviceList = { rows: AccountDevice[] | null; error: string };
/** A convidada não abre conta aqui: as máquinas do cofre dela voltam para a tela escolher quais entram. */
export type NameSignIn = { kind: 'account' } | { kind: 'guest'; host: string; servers: Server[] };
/** `password`: serviço sem a entrada pelo código. */
export type LoginCode = { kind: 'sent'; requestId: string } | { kind: 'guest' } | { kind: 'password' };
/** `taken`: o e-mail da Apple já é de uma conta, que se abre pelo código; ele vem vazio quando a Apple não o manda. */
export type AppleSignIn = { kind: 'done' } | { kind: 'cancelled' } | { kind: 'taken'; email: string };
type Step = 'signin' | 'signup' | 'password' | 'machine' | 'email' | 'reset' | 'code';

export interface ConnectState {
  ready: boolean;
  account: ConnectAccount | null;
  machines: ConnectMachine[] | null;
  machinesError: string;
  loadingMachines: boolean;
  /** Pedido de entrada por `machine_id`. Vive aqui, e não na tela: a aprovação leva até 10 minutos e o token sai uma vez só. */
  entries: Record<string, MachineEntry>;
  /** Este aparelho na conta: pendente espera um aparelho ou PC liberado tocar em Liberar. */
  device: ThisDevice | null;
  deviceError: string;
  /** Aparelhos da conta; só aparelho liberado consegue ler. */
  devices: DeviceList;
  notice: string;
  /** E-mail da conta; `null` enquanto não foi lido. */
  email: AccountEmail | null;
  emailError: string;
  /** Serviço sem as rotas de e-mail (404): a tela não mostra e-mail nem aviso. */
  emailSupported: boolean;
  /** Acabou de entrar: a tela "Você entrou" fica até a pessoa continuar. `created`: o e-mail ainda não tinha conta. */
  entered: { created: boolean } | null;
  /** O navegador está com a entrada ou o vínculo pelo Google. */
  googleWaiting: boolean;
  /** E-mail do Google que não vinculou, por já abrir outra conta com computadores. */
  googleTaken: string;
  /** O mesmo, pela Apple. */
  appleTaken: string;
  /** `null` enquanto não foi lido, em aparelho não liberado ou em serviço antigo. */
  settings: AccountSettings | null;
  load(): Promise<void>;
  /** Manda o código de entrada; convidada não recebe, porque a senha dela mora na máquina do dono. */
  sendLoginCode(email: string): Promise<LoginCode>;
  confirmLoginCode(requestId: string, email: string, code: string): Promise<void>;
  /** Entra pela folha da Apple. */
  signInApple(): Promise<AppleSignIn>;
  /** Vincula a Apple à conta aberta; fechar a folha não muda nada. */
  linkApple(): Promise<void>;
  unlinkApple(): Promise<void>;
  /** Abre o Google no navegador; no iPhone, por cima do app, e só volta com a entrada concluída ou desistida.
   *  `false` = serviço sem esta entrada. */
  startGoogle(): Promise<boolean>;
  /** Abre o Google no navegador para vinculá-lo à conta aberta; o retorno também chega por `finishGoogle`. */
  linkGoogle(): Promise<void>;
  unlinkGoogle(): Promise<void>;
  /** Retorno do navegador; sem pedido aberto neste aparelho não faz nada. */
  finishGoogle(params: { code?: string; error?: string }): Promise<'done' | 'ignored'>;
  leaveEntered(): void;
  /** Voltou do navegador ou escolheu outra forma: a tela para de esperar, e um retorno atrasado ainda entra. */
  stopWaitingGoogle(): void;
  /** Relê os aparelhos e os computadores da conta, e os que faltam entram neste app. */
  syncAccount(): Promise<void>;
  /** Cria a conta sem abri-la: a etapa do código vem antes, e `adoptAccount` segue o fluxo do login. */
  signUp(name: string, password: string, email: string): Promise<ConnectAccount>;
  adoptAccount(account: ConnectAccount): Promise<void>;
  refreshEmail(): Promise<void>;
  /** Pela senha, não pelo token; o e-mail novo fica pendente até o código. */
  changeEmail(name: string, password: string, email: string): Promise<void>;
  /** Na conta que só a Apple abre, a folha dela no lugar da senha; `false`: folha fechada. */
  addEmailWithApple(email: string): Promise<boolean>;
  confirmEmail(name: string, code: string): Promise<void>;
  /** Convidada não recupera aqui (erro com o motivo); conta, e-mail ou nome desconhecido recebem a mesma resposta. */
  requestReset(login: string): Promise<void>;
  /** Troca a senha pelo código e abre a conta com o nome que o serviço devolveu. */
  confirmReset(login: string, code: string, newPassword: string): Promise<void>;
  /** Campo único "conta ou usuário": conta abre aqui; convidada volta com as máquinas dela, sem tocar na conta. */
  signInAnywhere(name: string, password: string): Promise<NameSignIn>;
  signOut(): Promise<void>;
  endSessions(): Promise<void>;
  changePassword(oldPassword: string, newPassword: string): Promise<void>;
  /** Pergunta digitada à Ajuda. O erro leva a frase da tela e o `code` do serviço. */
  askHelp(question: string, history: HelpTurn[]): Promise<string>;
  /** Código que exclui a conta sem senha; devolve o pedido. */
  requestDeletionCode(): Promise<string>;
  /** Exclui a conta no serviço e sai dela neste aparelho. `session_ended`: a sessão daqui já tinha acabado e nada foi apagado.
   *  `beforeLeave` roda antes de a conta sair do aparelho (a folha que pediu fecha antes da tela trocar). */
  deleteAccount(proof: AccountDeletionProof, beforeLeave?: () => Promise<void>): Promise<'deleted' | 'session_ended'>;
  /** Pela Apple. `cancelled`: folha fechada ou conta trocada com ela aberta. */
  deleteAccountWithApple(beforeLeave?: () => Promise<void>): Promise<'deleted' | 'session_ended' | 'cancelled'>;
  refreshMachines(): Promise<void>;
  /** Pelo toque da pessoa: desfaz o "Tirar deste app" e pede a entrada. */
  enter(machine: ConnectMachine): Promise<Server | null>;
  /** Tira o computador só deste app, e ele não volta sozinho. */
  removeFromApp(machine: ConnectMachine): void;
  /** O mesmo pela tela de Máquinas, que tem o servidor e não o computador da conta. */
  forgetServer(server: Server): void;
  reenter(server: Server): Promise<void>;
  turnOnConnect(server: Server): Promise<boolean>;
  /** Registra ou relê este aparelho na conta e, liberado, a lista de aparelhos dela. Nunca rejeita: o erro fica no estado. */
  refreshDevices(): Promise<void>;
  /** Liberar ou recusar o pendente; recusar o liberado tira o acesso dele em todas as máquinas. */
  answerDevice(deviceId: string, approve: boolean): Promise<void>;
  /** Tira o acesso de vários (os de teste) e relê uma vez; tenta todos e rejeita com a frase da primeira falha. */
  revokeDevices(deviceIds: string[]): Promise<void>;
  /** Tira o computador da conta e o servidor dele deste app, e relê a lista. Falha rejeita com a frase da tela. */
  removeMachine(machine: ConnectMachine): Promise<void>;
  refreshSettings(): Promise<void>;
  setRequireApproval(on: boolean): Promise<void>;
  /** "Não fui eu": tira o aparelho e o que entrou com ele, também deste app. */
  denyDevice(deviceId: string): Promise<void>;
}

const CODES: Record<string, () => string> = {
  connect_device_pending: m.connect_error_device_pending,
  connect_wrong_password: m.connect_error_wrong_password,
  connect_device_revoked: m.connect_error_device_revoked,
  connect_device_required: m.connect_error_device_required,
  connect_vault_failed: m.connect_error_vault,
  connect_machine_remove_unavailable: m.connect_error_machine_remove_unavailable,
  connect_device_denied: m.connect_error_denied,
  connect_approval_expired: m.connect_error_expired,
  connect_token_lost: m.connect_error_token_lost,
  connect_secure_random_unavailable: m.connect_error_secure_random,
  connect_response_invalid: m.mobile_machines_invalid_response,
  connect_install_id_unreadable: m.connect_error_install_id,
  connect_email_invalid: m.connect_email_invalid,
  connect_email_taken: m.connect_email_taken,
  connect_email_unavailable: m.connect_email_unavailable,
  connect_code_mismatch: m.connect_email_code_wrong,
  connect_email_unconfirmed: m.help_email_unconfirmed,
  connect_help_limit: m.help_limit_title,
  connect_help_unavailable: m.help_unavailable,
  connect_google_unavailable: m.connect_error_google_unavailable,
  connect_same_login: m.connect_error_same_login,
  connect_wrong_code: m.connect_email_code_wrong,
  // Entrada pelo nome: conta e convidada caem no mesmo erro, para a tela não dizer qual dos dois existe.
  credentials_mismatch: m.login_credentials_mismatch,
  network_failed: m.connect_error_network,
  connect_too_many_attempts: m.connect_error_limit,
  sync_too_many_attempts: m.connect_error_limit,
  sync_unavailable: m.login_guest_unavailable,
  sync_request_failed: m.login_guest_unavailable,
  sync_insecure: m.login_guest_unavailable,
  sync_vault_unreadable: m.mobile_sync_login_vault,
  sync_vault_missing: m.mobile_sync_login_vault,
};

const statusOf = (error: unknown) => (error as { status?: number }).status;

function failure(error: unknown, step: Step): string {
  const code = (error as { code?: string }).code ?? '';
  // Na troca de e-mail quem prova é a senha atual, não o nome.
  if (step === 'email' && code === 'credentials_mismatch') return m.connect_error_wrong_password();
  const known = CODES[code];
  if (known) return known();
  const status = statusOf(error);
  if (status === undefined) return m.connect_error_network();
  if (status === 429) return m.connect_error_limit();
  if (status >= 500) return m.connect_error_unavailable();
  // Serviço anterior ao e-mail não tem as rotas.
  if ((step === 'email' || step === 'reset') && status === 404) return m.connect_email_unavailable();
  if (step === 'reset' && status === 422) return m.connect_password_help();
  if (step === 'code' && status === 422) return m.connect_email_invalid();
  if (status === 422) return m.connect_account_rules();
  if ((step === 'signin' || step === 'code') && status === 403) return m.connect_error_inactive();
  if (step === 'signup' && status === 409) return m.connect_error_name_taken();
  if (step === 'password' && status === 401) return m.connect_error_wrong_password();
  if (step === 'machine' && status === 409) return m.connect_error_not_linked();
  return m.connect_error_refused();
}

const GOOGLE_ERRORS: Record<string, () => string> = {
  google_cancelled: m.login_google_cancelled,
  google_email_unproven: m.login_google_unproven,
};

/** O erro da Apple vai ao diário e vira a frase da tela. `down`: serviço sem a chave ou anterior a esta entrada (404). */
function appleFailure(error: unknown, refused: string, down = refused): Error {
  const status = statusOf(error);
  const { code = 'connect_apple_unavailable' } = error as { code?: string };
  // `ERR_` é a recusa do próprio iPhone.
  const byPhone = code.startsWith('ERR_');
  const reason = code === 'connect_apple_unavailable' ? code : !byPhone ? 'connect_apple_network'
    : code === 'ERR_REQUEST_UNKNOWN' ? 'err_request_unknown' : 'err_request_failed';
  registrarDiag({ evento: 'connect.apple_failed', nivel: 'aviso', codigo: status === undefined ? reason : String(status) });
  if (status === 404 || code === 'connect_apple_unavailable') return new Error(down);
  return new Error(status === 401 || byPhone ? refused : failure(error, 'signin'));
}

// Recusa, limite e cartão que venceu não mudam por insistir: esperam a pessoa.
const FINAL_CODES: readonly unknown[] = ['connect_device_denied', 'connect_approval_expired', 'connect_token_lost', 'connect_secure_random_unavailable'];
const retryable = (error: unknown) => {
  const status = statusOf(error);
  return status === undefined ? !FINAL_CODES.includes((error as { code?: unknown }).code) : status >= 500;
};

const accountKey = (prefix: string, account: ConnectAccount, id: string) => `${prefix}:${account.serviceUrl}|${account.name}|${id}`;
const removedKey = (host: string) => `${REMOVED_KEY}:${host}`;
export const removedFromApp = (machine: ConnectMachine) => prefs.getBoolean(removedKey(machine.host)) === true;
export const noticeSeen = (account: ConnectAccount, key: string) => prefs.getBoolean(accountKey(NOTICE_SEEN_KEY, account, key)) === true;
export const markNoticeSeen = (account: ConnectAccount, key: string) => prefs.set(accountKey(NOTICE_SEEN_KEY, account, key), true);

function isAccount(value: unknown): value is ConnectAccount {
  const saved = value as Partial<ConnectAccount> | null;
  return !!saved && typeof saved.serviceUrl === 'string' && typeof saved.token === 'string' && typeof saved.name === 'string';
}

const deviceName = () => (Constants.deviceName || Platform.OS).slice(0, 64);

const INSTALL_KEY = 'cp_connect_install_id_v1';
// O mesmo valor em todos os pedidos deste aparelho: o pedido novo troca o pendente anterior, nunca dá acesso.
// Sem `id` (cofre ou falta de gerador seguro, já no diário), o pedido sai sem ele.
type InstallId = { id?: string };
let reading: Promise<InstallId> | null = null;
// "Entrar em todas" pede o id várias vezes de uma vez: uma leitura só, senão cada pedido nasceria com o seu.
const installId = () => (reading ??= readInstallId().finally(() => { reading = null; }));
// Cofre que não responde deixaria a máquina em "pedindo" para sempre.
const INSTALL_VAULT_MS = 5_000;
async function withinVaultTime<T>(work: Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([work, new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error('timeout')), INSTALL_VAULT_MS); })]);
  } finally { clearTimeout(timer); }
}
async function readInstallId(): Promise<InstallId> {
  let saved: string | null;
  try { saved = await withinVaultTime(SecureStore.getItemAsync(INSTALL_KEY)); }
  catch {
    // Gerar outro aqui deixaria o pedido antigo pendente ao lado do novo: o pedido para com erro e "tentar de novo"
    // relê o mesmo cofre.
    registrarDiag({ evento: 'connect.install_id_unreadable', nivel: 'aviso', codigo: 'connect_install_id_unreadable' });
    throw Object.assign(new Error(m.connect_error_install_id()), { code: 'connect_install_id_unreadable' });
  }
  if (saved && validInstallField(saved)) return { id: saved };
  // Só aqui gerar outro é certo: o servidor recusaria este em todo pedido.
  if (saved) registrarDiag({ evento: 'connect.install_id_invalid', nivel: 'aviso', codigo: 'connect_install_id_invalid' });
  if (!globalThis.crypto?.getRandomValues) {
    registrarDiag({ evento: 'connect.install_id_no_random', nivel: 'aviso', codigo: 'connect_install_id_no_random' });
    return {};
  }
  const id = Array.from(globalThis.crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, '0')).join('');
  try { await withinVaultTime(SecureStore.setItemAsync(INSTALL_KEY, id)); }
  catch {
    registrarDiag({ evento: 'connect.install_id_unsaved', nivel: 'aviso', codigo: 'connect_install_id_unsaved' });
    return {};
  }
  return { id };
}

/** Código que este celular mostra para quem libera conferir; vazio quando o aparelho não tem identificador. */
export async function readInstallCode(): Promise<string> {
  try {
    const { id } = await installId();
    return id ? installCode(id) : '';
  } catch {
    return '';
  }
}

/** Máquinas da conta ligadas, liberadas e fora deste aparelho, ou que recusaram a credencial dele: quem o libera é a conta. */
export function missingMachines(machines: ConnectMachine[] | null, servers: Server[]): ConnectMachine[] {
  const own = ownServers(servers);
  return (machines ?? []).filter((machine) => machine.online && machine.device_status !== 'pending' && !own.some((server) => sameMachine(server, machine) && !needsEntry(server) && !server.connectOff));
}

export function sameMachine(server: Server, machine: ConnectMachine): boolean {
  return server.connectHost === machine.host || hostOf(server) === machine.host;
}

function hostOf(server: Server): string | null {
  try { return new URL(server.connect?.url ?? server.baseUrl).hostname; }
  catch { return null; }
}

const sameRow = (a: ConnectMachine, b: ConnectMachine) =>
  a.machine_id === b.machine_id && a.name === b.name && a.host === b.host && a.online === b.online
  // `last_seen` de quem está no ar muda a cada sinal e não aparece na legenda.
  && (a.online || (a.last_seen ?? null) === (b.last_seen ?? null)) && (a.city ?? null) === (b.city ?? null)
  && (a.device_status ?? null) === (b.device_status ?? null);

const sameDevice = (a: AccountDevice, b: AccountDevice) =>
  a.device_id === b.device_id && a.name === b.name && a.status === b.status && a.created_at === b.created_at
  && a.approved_at === b.approved_at && a.revoked_at === b.revoked_at && (a.install_code ?? null) === (b.install_code ?? null)
  && a.kind === b.kind && !!a.self_approved === !!b.self_approved && (a.login ?? null) === (b.login ?? null) && (a.last_used ?? null) === (b.last_used ?? null) && (a.city ?? null) === (b.city ?? null) && !!a.test === !!b.test;

/** Pedaço da legenda de uma linha: texto, cidade (desenhada com o pino) e o ponto de ligado/desligado. */
export type LegendPart = { text?: string; city?: string; dot?: 'on' | 'off' };
export const legendText = (parts: LegendPart[]) => parts.map((part) => [part.text, part.city].filter(Boolean).join(' ')).join(' · ');

const DAY = 86_400;
/** Tempo desde `ts` (segundos): "agora há pouco", "há 5 min", "há 2 h", "ontem", "há 6 dias". */
export function since(ts: number, now = Date.now() / 1000): string {
  const diff = Math.max(0, now - ts);
  if (diff < 60) return m.connect_ago_now();
  if (diff < 3600) return m.connect_ago_min({ n: Math.floor(diff / 60) });
  if (diff < DAY) return m.connect_ago_hours({ n: Math.floor(diff / 3600) });
  const days = Math.floor(diff / DAY);
  return days === 1 ? m.connect_ago_yesterday() : m.connect_ago_days({ n: days });
}

function released(ts: number | null | undefined, many: boolean): LegendPart[] {
  if (!ts) return [];
  const day = new Date(ts * 1000);
  if (day.toDateString() === new Date().toDateString()) return [{ text: many ? m.connect_released_many_today() : m.connect_released_today() }];
  const date = day.toLocaleDateString(intlLocale(), { day: '2-digit', month: '2-digit' });
  return [{ text: many ? m.connect_released_many_on({ date }) : m.connect_released_on({ date }) }];
}

// Campo ausente (serviço antigo, sem base de localização) some da legenda.
const cityOf = (city: string | null | undefined): LegendPart[] => (city ? [{ city }] : []);
const usedOf = (row: AccountDevice): LegendPart[] => (row.last_used ? [{ text: m.connect_used({ when: since(row.last_used) }) }] : []);

export const deviceLegend = (row: AccountDevice): LegendPart[] => [...cityOf(row.city), ...usedOf(row), ...released(row.approved_at, false)];

export const requestLegend = (row: AccountDevice): LegendPart[] =>
  [...cityOf(row.city), { text: since(row.created_at) }, ...(row.install_code ? [{ text: m.connect_request_code({ code: row.install_code }) }] : [])];

/** Os aparelhos de teste numa linha só: nome, cidade e uso do mais recente. */
export function testGroup(rows: AccountDevice[]): { name: string; legend: LegendPart[] } {
  const seen = (row: AccountDevice) => row.last_used ?? row.approved_at ?? row.created_at;
  const newest = rows.reduce((a, b) => (seen(b) > seen(a) ? b : a));
  const approved = Math.max(0, ...rows.map((row) => row.approved_at ?? 0));
  return { name: newest.name, legend: [...cityOf(newest.city), ...usedOf(newest), ...released(approved, rows.length > 1)] };
}

export function machineLegend(machine: ConnectMachine): LegendPart[] {
  return machine.online ? [{ dot: 'on', text: m.connect_computer_online() }, ...cityOf(machine.city)]
    : [{ dot: 'off', text: m.connect_computer_off() }, ...(machine.last_seen
      ? [{ text: (machine.city ? m.connect_seen_in : m.connect_seen)({ when: since(machine.last_seen) }), city: machine.city ?? undefined }]
      : cityOf(machine.city))];
}

export type MachineStatus = { kind: 'in' | 'adding' | 'waiting' | 'off' | 'removed' | 'failed' | 'refused' | 'unknown'; error?: string };

/** A situação de um computador da conta neste app. `access`: este aparelho na conta; `unknown` = não deu para saber. */
export function machineStatus(machine: ConnectMachine, { server, entry, access, removed }: {
  server?: Server; entry?: MachineEntry; access: 'ok' | 'blocked' | 'unknown'; removed: boolean;
}): MachineStatus {
  if (entry?.phase === 'asking') return { kind: 'adding' };
  if (entry?.phase === 'waiting') return { kind: 'waiting' };
  if (server && !server.disabled) return { kind: 'in' };
  if (entry) return { kind: 'failed', error: entry.error };
  if (server) return { kind: 'refused', error: m.connect_refused_help() };
  if (removed) return { kind: 'removed' };
  if (!machine.online) return { kind: 'off' };
  if (machine.device_status === 'pending') return { kind: 'waiting' };
  // Liberado e fora do app, o pedido dele já está saindo.
  return { kind: access === 'ok' ? 'adding' : access === 'blocked' ? 'waiting' : 'unknown' };
}

export type NewDeviceNotice = { key: string; row: AccountDevice };
/** Quem entrou sozinho na conta depois deste aparelho, um aviso por login: o PC e o app dele entram juntos. */
export function newDeviceNotices(rows: AccountDevice[] | null, selfId: string | undefined, seen: (key: string) => boolean): NewDeviceNotice[] {
  const self = rows?.find((row) => row.device_id === selfId);
  if (!rows || !self) return [];
  const notices = new Map<string, AccountDevice>();
  for (const row of rows) {
    if (row.status !== 'approved' || !row.self_approved || row.created_at <= self.created_at || (row.login && row.login === self.login)) continue;
    const key = row.login || row.device_id;
    if (seen(key)) continue;
    if (row.kind === 'machine' || !notices.has(key)) notices.set(key, row);
  }
  return [...notices].map(([key, row]) => ({ key, row }));
}

/** Pedidos esperando liberação, celular ou computador; o deste aparelho é o cartão da espera, não um pedido. */
export const accessRequests = (rows: AccountDevice[] | null, self?: string) =>
  (rows ?? []).filter((row) => row.status === 'pending' && row.device_id !== self);

/** Celulares liberados: este aparelho, os outros e os de teste à parte. Computador da conta fica na lista dele. */
export function accountPhones(rows: AccountDevice[] | null, self?: string) {
  const approved = (rows ?? []).filter((row) => row.status === 'approved' && row.kind !== 'machine');
  // O usado por último primeiro, como no desktop; sem uso, no fim.
  const others = approved.filter((row) => row.device_id !== self).sort((a, b) => (b.last_used ?? 0) - (a.last_used ?? 0));
  return { self: approved.find((row) => row.device_id === self) ?? null, phones: others.filter((row) => !row.test),
    tests: others.filter((row) => row.test), total: approved.length };
}

/** Recusada sem senha do dono para onde voltar: só um pedido novo devolve a entrada. */
export const needsEntry = (server: Server) => !!server.disabled && (server.credential === 'device' || !!server.connectOff);

/** Só quem tem credencial de aparelho está numa máquina com Connect. */
export const connectServers = (servers: Server[]) => ownServers(servers).filter((s) => !s.disabled && s.credential === 'device');

const vaultFailed = () => Object.assign(new Error('connect_vault_failed'), { code: 'connect_vault_failed' });

function savedDevice(raw: string | null, account: ConnectAccount): AccountDeviceKey | null {
  let saved: Record<string, unknown> | null;
  // Registro estragado não volta a valer: um pedido novo substitui.
  try { saved = raw ? JSON.parse(raw) as Record<string, unknown> | null : null; }
  catch { return null; }
  // Aparelho de outra conta (ou serviço) não vale aqui: esta conta registra o seu.
  // A caixa do nome não muda a conta: o aparelho guardado como "Ana" vale para "ana".
  if (!saved || typeof saved.name !== 'string' || normalizeGuestUser(saved.name) !== normalizeGuestUser(account.name)
    || saved.serviceUrl !== account.serviceUrl) return null;
  return typeof saved.id === 'string' && typeof saved.secret === 'string' ? { id: saved.id, secret: saved.secret } : null;
}

export const useConnect = create<ConnectState>((set, get) => {
  let devicesRead: Promise<void> | null = null;
  let readAgain = false;
  let listAnswered = false;
  let machinesRead = 0;
  let newestMachines: Promise<void> = Promise.resolve();
  // As máquinas são perguntadas uma vez por aparelho e login: sem rota (máquina antiga), perguntar de novo não muda nada.
  const vouched = new Set<string>();
  // Sessão que acabou de provar o e-mail: por ela o aparelho entra liberado.
  let provenToken = '';
  let addTimer: ReturnType<typeof setTimeout> | undefined;
  // Entrar em outra conta ou sair muda o número: a confirmação que ainda estava no caminho não reabre a anterior.
  let authTurn = 0;
  // Mudar o ajuste muda o número: a leitura que saiu antes traria o valor antigo.
  let settingsTurn = 0;
  // Os que saíram do app com uma entrada em voo: ela não os traz de volta.
  const dropped = new Map<string, number>();
  /** A partir de quando cada endereço, tendo recusado a credencial que deu, pode dar outra sozinho. */
  const reenterAt = new Map<string, number>();

  const sessionOf = (account: ConnectAccount): AccountSession => {
    const device = get().device;
    return { ...account, device: device ? { id: device.id, secret: device.secret } : undefined };
  };

  // Pendente que já entrou numa máquina pela aprovação antiga: ela prova o segredo ao serviço e o libera (migração).
  async function vouch(device: AccountDeviceKey): Promise<boolean> {
    const servers = connectServers(useServers.getState().servers);
    if (!servers.length || vouched.has(device.id)) return false;
    vouched.add(device.id);
    for (const server of servers) {
      try {
        await vouchAccountDevice(server, device.id, device.secret, AbortSignal.timeout(DEVICES_TIMEOUT_MS));
        return true;
      } catch (error) {
        registrarDiag({ evento: 'connect.vouch_failed', nivel: 'aviso', codigo: String(statusOf(error) ?? 'connect_vouch_network') }, server.baseUrl);
      }
    }
    return false;
  }

  async function checkDevice(account: ConnectAccount) {
    const before = get().device;
    let key: AccountDeviceKey | null = before;
    if (!key) {
      try { key = savedDevice(await withinVaultTime(SecureStore.getItemAsync(DEVICE_KEY)), account); }
      // Registrar outro por cima apagaria um aparelho talvez já liberado.
      catch { throw vaultFailed(); }
    }
    let status: AccountDeviceStatus | null = null;
    if (key) {
      // 404: o pedido venceu sem resposta (ou a conta não o conhece): vale um pedido novo.
      try { status = await deviceStatus({ ...account, device: key }); }
      catch (error) { if (statusOf(error) !== 404) throw error; }
    }
    // A prova vale poucos minutos: o guardado que ainda espera, ou perdeu o acesso, se registra de novo com ela.
    if (!key || !status || (provenToken === account.token && status !== 'approved')) {
      const registered = await registerDevice(account, deviceName(), (await installId()).id);
      key = registered.device;
      try { await withinVaultTime(SecureStore.setItemAsync(DEVICE_KEY, JSON.stringify({ name: account.name, serviceUrl: account.serviceUrl, ...key }))); }
      catch { throw vaultFailed(); }
      status = registered.status;
    }
    if (provenToken === account.token) provenToken = '';
    if (status === 'pending' && await vouch(key)) status = await deviceStatus({ ...account, device: key });
    if (get().account?.token !== account.token) return;
    set({ device: { ...key, status }, deviceError: '' });
    // Liberado agora: relê as máquinas, que entram neste app; o que falhou sem a liberação tenta de novo.
    if (status === 'approved' && before?.status !== 'approved') {
      set((state) => ({ entries: Object.fromEntries(Object.entries(state.entries).filter(([, entry]) => entry.phase !== 'failed')) }));
      void get().refreshMachines();
    }
  }

  async function readDevicesOnce() {
    const { account } = get();
    if (!account) return;
    const same = () => get().account?.token === account.token;
    // Liberado com a lista respondendo: a recusa dela já marca pendente ou revogado (`refusedDevice`), e o status à
    // parte seria uma chamada a mais por releitura. Falha da lista volta a conferir o status.
    const known = listAnswered && get().device?.status === 'approved' && !get().deviceError;
    if (!known) {
      listAnswered = false;
      try { await checkDevice(account); }
      catch (error) {
        if (!same()) return;
        if (statusOf(error) === 401) await dropAccount(m.connect_session_ended());
        else set({ deviceError: failure(error, 'machine') });
        return;
      }
    }
    if (get().device?.status !== 'approved') return;
    try {
      const rows = await listAccountDevices(sessionOf(account));
      if (!same()) return;
      listAnswered = true;
      // Releitura igual à anterior mantém o objeto: a lista na tela não redesenha.
      set((state) => {
        const before = state.devices.rows;
        const next = rows.map((row) => before?.find((old) => sameDevice(old, row)) ?? row);
        const unchanged = !state.devices.error && before !== null && before.length === next.length
          && next.every((row, i) => row === before[i]);
        return unchanged ? state : { devices: { rows: next, error: '' } };
      });
    } catch (error) {
      listAnswered = false;
      if (!same()) return;
      if (statusOf(error) === 401) await dropAccount(m.connect_session_ended());
      else { refusedDevice(error); set((state) => ({ devices: { rows: state.devices.rows, error: failure(error, 'machine') } })); }
    }
  }

  // O serviço diz que este aparelho não está liberado: a tela volta a mostrar a espera ou a perda do acesso.
  function refusedDevice(error: unknown) {
    const code = (error as { code?: string }).code;
    const status = code === 'connect_device_revoked' ? 'revoked' : code === 'connect_device_pending' ? 'pending' : null;
    if (status) set((state) => (state.device ? { device: { ...state.device, status } } : {}));
  }

  async function readMachines(account: ConnectAccount) {
    const read = ++machinesRead;
    // Só a leitura mais nova da mesma conta escreve: uma resposta atrasada não desfaz a recente.
    const current = () => read === machinesRead && get().account?.token === account.token;
    set({ loadingMachines: true });
    try {
      const fresh = await listMachines(account);
      if (!current()) return;
      const before = get().machines ?? [];
      const machines = fresh.map((row) => before.find((old) => sameRow(old, row)) ?? row);
      set({ machines, loadingMachines: false, machinesError: '' });
    } catch (error) {
      if (!current()) return;
      if (statusOf(error) === 401) { await dropAccount(m.connect_session_ended()); return; }
      set({ loadingMachines: false, machinesError: failure(error, 'machine') });
    }
    // Também com a leitura falhando: quem espera a hora de tentar de novo não pode perder o relógio.
    addMissing();
  }

  const setEntry = (id: string, entry: MachineEntry | null) => set((state) => {
    const entries = { ...state.entries };
    if (entry) entries[id] = entry;
    else delete entries[id];
    return { entries };
  });

  /** Põe neste app os computadores da conta que faltam: um pedido por computador, e o que falhou espera a hora dele. */
  function addMissing() {
    clearTimeout(addTimer);
    const { account, device, machines } = get();
    const { servers, ready, vaultReadable } = useServers.getState();
    // Sem a lista salva, um computador que já está no app pareceria faltar.
    if (!account || device?.status !== 'approved' || !ready || !vaultReadable) return;
    for (const machine of machines ?? []) {
      // Desligado não falhou: entra quando ligar, sem a espera da tentativa anterior.
      if (!machine.online && get().entries[machine.machine_id]?.retryAt) setEntry(machine.machine_id, null);
    }
    let next = Infinity;
    for (const machine of missingMachines(machines, servers)) {
      const entry = get().entries[machine.machine_id];
      if (removedFromApp(machine) || (entry && !entry.retryAt)) continue;
      const wait = Math.max(entry?.retryAt ?? 0, reenterAt.get(machine.host) ?? 0) - Date.now();
      if (wait > 0) next = Math.min(next, wait);
      else void requestEntry(machine);
    }
    if (next < Infinity) addTimer = setTimeout(() => { void get().refreshMachines(); }, next);
  }

  async function requestEntry(machine: ConnectMachine): Promise<Server | null> {
    const { account, entries } = get();
    const id = machine.machine_id;
    const { phase, fails = 0 }: Partial<MachineEntry> = entries[id] ?? {};
    if (!account || !machine.online || phase === 'asking' || phase === 'waiting') return null;
    setEntry(id, { phase: 'asking' });
    const droppedBefore = dropped.get(id);
    // A entrada é da conta que pediu: trocada no meio da espera, o resultado não marca a conta nova.
    const sameAccount = () => get().account?.token === account.token;
    try {
      const install = await installId();
      const server = await addMachine(sessionOf(account), machine, deviceName(),
        () => { if (sameAccount()) setEntry(id, { phase: 'waiting' }); }, install.id);
      if (dropped.get(id) !== droppedBefore) return null;
      // O token sai uma vez só e a máquina é desta pessoa: guarda mesmo se a conta mudou.
      const saved = useServers.getState().addConnected(server);
      reenterAt.set(machine.host, Date.now() + REENTER_AFTER_MS);
      if (sameAccount()) setEntry(id, null);
      return saved;
    } catch (error) {
      if (!sameAccount()) return null;
      refusedDevice(error);
      setEntry(id, { phase: 'failed', error: failure(error, 'machine'),
        ...(retryable(error) ? { fails: fails + 1, retryAt: Date.now() + ADD_RETRY_MS[Math.min(fails, ADD_RETRY_MS.length - 1)] } : {}) });
      // O 401 pode ser do bilhete, na máquina, ou da conta, no serviço: reler a lista diz qual foi.
      if (statusOf(error) === 401) void get().refreshMachines();
      else addMissing();
      return null;
    }
  }

  // Fora da conta (ou deste app) a entrada guardada só ficaria recusando.
  function dropServers(machine: ConnectMachine) {
    dropped.set(machine.machine_id, (dropped.get(machine.machine_id) ?? 0) + 1);
    const servers = useServers.getState();
    for (const server of ownServers(servers.servers).filter((candidate) => sameMachine(candidate, machine))) servers.remove(server.id);
  }

  const noDevices: DeviceList = { rows: null, error: '' };
  const signedOut = (notice: string) => set({ account: null, machines: null, machinesError: '', loadingMachines: false, entries: {},
    device: null, deviceError: '', devices: noDevices, notice, email: null, emailError: '', emailSupported: true, entered: null, googleWaiting: false,
    googleTaken: '', appleTaken: '', settings: null });

  // O token já não vale: a falha ao apagar só deixa um token morto, que o próximo 401 limpa.
  async function dropAccount(notice: string) {
    await SecureStore.deleteItemAsync(KEY).catch(() => {
      registrarDiag({ evento: 'connect.conta_nao_apagada', nivel: 'aviso', codigo: 'connect_account_delete_failed' });
    });
    signedOut(notice);
  }

  async function accountSession(step: Step, rawName: string, login: (name: string) => Promise<AccountSession>): Promise<ConnectAccount> {
    const typed = normalizeGuestUser(rawName);
    try {
      const session = await login(typed);
      return { ...session, name: session.name ?? typed };
    } catch (error) { throw new Error(failure(error, step)); }
  }

  /** `email`: o que esta entrada acabou de provar. */
  async function adopt(session: AccountSession, name: string, entered: ConnectState['entered'] = null, email = '') {
    const account = { ...session, name: normalizeGuestUser(name) };
    authTurn++;
    try { await SecureStore.setItemAsync(KEY, JSON.stringify(account)); }
    catch { throw new Error(m.connect_error_vault()); }
    vouched.clear();
    reenterAt.clear();
    set({ account, machines: null, machinesError: '', entries: {}, device: null, deviceError: '', devices: noDevices, notice: '',
      email: email ? { email, pending: null } : null, emailError: '', emailSupported: true, entered, googleWaiting: false, googleTaken: '', appleTaken: '', settings: null });
    void get().refreshMachines();
    // No login: o aparelho se registra (ou reaproveita o guardado) e diz se já está liberado.
    await get().refreshDevices();
  }

  function adoptProven({ account, name, created }: SignedIn, email = '') {
    provenToken = account.token;
    return adopt(account, name, { created }, email);
  }

  async function openGoogle(url: string, pending: PendingGoogle, failed: string) {
    if (Platform.OS === 'ios') return googleInApp(url, pending, failed);
    try { await withinVaultTime(savePendingGoogle(pending)); }
    catch { throw new Error(m.connect_error_vault()); }
    try { await Linking.openURL(url); }
    catch { throw new Error(failed); }
  }

  /** No iPhone a loja recusa a entrada que sai do app: o retorno chega aqui, e não pela rota `connect-login`. */
  async function googleInApp(url: string, pending: PendingGoogle, failed: string) {
    let back: string | null;
    try { back = await openGoogleSession(url); }
    catch {
      registrarDiag({ evento: 'connect.google_failed', nivel: 'aviso', codigo: 'connect_google_session_failed' });
      throw new Error(failed);
    }
    const answer = back === null ? null : new URL(back).searchParams;
    const code = answer?.get('code') ?? undefined;
    const refusal = answer?.get('error') ?? undefined;
    // Fechar a folha ou recusar no Google é desistência: a tela volta como estava, sem erro.
    if (!code && (!refusal || refusal === 'google_cancelled')) {
      set({ googleWaiting: false });
      return;
    }
    await settleGoogle(pending, code, refusal);
  }

  async function settleGoogle({ verifier, link }: PendingGoogle, code: string | undefined, refusal: string | undefined): Promise<'done' | 'ignored'> {
    await get().load();
    set({ googleWaiting: false });
    if (link !== undefined) return finishLink(link, verifier, code, refusal);
    const turn = authTurn;
    if (!code) throw new Error((GOOGLE_ERRORS[refusal ?? ''] ?? m.login_google_failed)());
    let signed: SignedIn;
    try { signed = await finishGoogleLogin(CONNECT_SERVICE_URL, code, verifier); }
    catch (error) {
      // Aqui o código é o do navegador, não o que a pessoa digita.
      throw new Error(statusOf(error) === 401 ? m.login_google_failed() : failure(error, 'code'));
    }
    if (turn !== authTurn) return 'ignored';
    await adoptProven(signed);
    return 'done';
  }

  /** 401 sem outro motivo: a sessão deste aparelho já tinha acabado, e nada foi apagado. */
  async function sessionEnded(account: ConnectAccount, beforeLeave?: () => Promise<void>): Promise<'session_ended'> {
    if (get().account?.token === account.token) { await beforeLeave?.(); await dropAccount(m.connect_session_ended()); }
    return 'session_ended';
  }

  /** O vínculo é da conta que o pediu: com outra aberta, ou nenhuma, o retorno não vale. */
  async function finishLink(name: string, verifier: string, code: string | undefined, refusal: string | undefined): Promise<'done' | 'ignored'> {
    const { account } = get();
    if (account?.name !== name) throw new Error(m.connect_google_failed());
    if (!code) throw new Error(refusal === 'google_cancelled' ? m.connect_google_cancelled() : m.connect_google_failed());
    // App aberto pelo retorno: sem a credencial do aparelho o serviço recusa.
    if (!get().device) await get().refreshDevices();
    const same = () => get().account?.token === account.token;
    if (!same()) return 'ignored';
    settingsTurn++;
    let answer: Awaited<ReturnType<typeof finishGoogleLink>>;
    try { answer = await finishGoogleLink(sessionOf(account), code, verifier); }
    catch {
      if (!same()) return 'ignored';
      // A resposta pode ter se perdido com o vínculo já feito.
      void get().refreshSettings();
      throw new Error(m.connect_google_failed());
    }
    if (!same()) return 'ignored';
    settingsTurn++;
    set('taken' in answer ? { googleTaken: answer.taken } : { settings: answer.settings, googleTaken: '' });
    return 'done';
  }

  async function changeSettings(work: (session: AccountSession) => Promise<AccountSettings>) {
    const { account } = get();
    if (!account) throw new Error(m.connect_session_ended());
    settingsTurn++;
    try {
      const settings = await work(sessionOf(account));
      settingsTurn++;
      if (get().account?.token === account.token) set({ settings });
    } catch (error) {
      if (get().account?.token !== account.token) return;
      void get().refreshSettings();
      throw new Error(failure(error, 'machine'));
    }
  }

  return {
    ready: false,
    account: null,
    machines: null,
    machinesError: '',
    loadingMachines: false,
    entries: {},
    device: null,
    deviceError: '',
    devices: noDevices,
    notice: '',
    email: null,
    emailError: '',
    emailSupported: true,
    entered: null,
    googleWaiting: false,
    googleTaken: '',
    appleTaken: '',
    settings: null,
    async load() {
      if (get().ready) return;
      try {
        const raw = await SecureStore.getItemAsync(KEY);
        const saved: unknown = raw === null ? null : JSON.parse(raw);
        if (saved !== null && !isAccount(saved)) throw new Error('connect_account_unreadable');
        set({ ready: true, account: isAccount(saved) ? { ...saved, name: normalizeGuestUser(saved.name) } : null });
      } catch {
        registrarDiag({ evento: 'connect.conta_ilegivel', nivel: 'aviso', codigo: 'connect_account_unreadable' });
        set({ ready: true, notice: m.connect_error_vault() });
      }
    },
    signUp: (rawName, password, email) => accountSession('signup', rawName, (name) => signUp(CONNECT_SERVICE_URL, name, password, email.trim())),
    adoptAccount: (account) => adopt(account, account.name),
    async sendLoginCode(rawEmail) {
      const email = normalizeGuestUser(rawEmail);
      try {
        if ((await lookupName(email, CONNECT_SERVICE_URL)).kind === 'guest') return { kind: 'guest' };
        return { kind: 'sent', requestId: await requestLoginCode(CONNECT_SERVICE_URL, email) };
      } catch (error) {
        if (statusOf(error) === 404) return { kind: 'password' };
        throw new Error(failure(error, 'code'));
      }
    },
    async confirmLoginCode(requestId, rawEmail, code) {
      const email = normalizeGuestUser(rawEmail);
      // A conta guardada é lida antes: lida depois, a leitura atrasada apagaria a que esta entrada abre.
      await get().load();
      const turn = authTurn;
      let signed: SignedIn;
      try { signed = await confirmServiceLoginCode(CONNECT_SERVICE_URL, requestId, email, code); }
      catch (error) { throw new Error(failure(error, 'code')); }
      if (turn !== authTurn) return;
      await adoptProven(signed, email);
    },
    async signInApple() {
      // A conta guardada é lida antes: lida depois, a leitura atrasada apagaria a que esta entrada abre.
      await get().load();
      const turn = authTurn;
      let email = '';
      let signed: SignedIn;
      try {
        const answer = await requestAppleProof(await startAppleLogin(CONNECT_SERVICE_URL));
        if (!answer) return { kind: 'cancelled' };
        email = answer.email;
        signed = await finishAppleLogin(CONNECT_SERVICE_URL, answer.proof);
      } catch (error) {
        if ((error as { code?: string }).code === 'connect_apple_email_has_account') return { kind: 'taken', email };
        throw appleFailure(error, m.login_apple_failed(), m.connect_error_apple_unavailable());
      }
      if (turn !== authTurn) return { kind: 'cancelled' };
      await adoptProven(signed);
      return { kind: 'done' };
    },
    async linkApple() {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      const same = () => get().account?.token === account.token;
      set({ appleTaken: '' });
      try {
        const answer = await requestAppleProof(await startAppleLink(sessionOf(account)));
        if (!answer || !same()) return;
        settingsTurn++;
        const linked = await finishAppleLink(sessionOf(account), answer.proof);
        if (!same()) return;
        settingsTurn++;
        set('taken' in linked ? { appleTaken: linked.taken } : { settings: linked.settings });
      } catch (error) {
        if (!same()) return;
        // A resposta pode ter se perdido com o vínculo já feito.
        void get().refreshSettings();
        throw appleFailure(error, m.connect_apple_failed());
      }
    },
    unlinkApple: () => changeSettings(unlinkServiceApple),
    async startGoogle() {
      let pair: ReturnType<typeof newGooglePair>;
      let url: string;
      try {
        pair = newGooglePair();
        url = await startGoogleLogin(CONNECT_SERVICE_URL, pair.challenge, GOOGLE_REDIRECT);
      } catch (error) {
        if (statusOf(error) === 404) return false;
        throw new Error(failure(error, 'code'));
      }
      await openGoogle(url, { verifier: pair.verifier }, m.login_google_failed());
      // No iPhone a entrada já terminou aqui.
      if (Platform.OS !== 'ios') set({ googleWaiting: true });
      return true;
    },
    async linkGoogle() {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      const same = () => get().account?.token === account.token;
      set({ googleTaken: '', googleWaiting: true });
      try {
        let pair: ReturnType<typeof newGooglePair>;
        let url: string;
        try {
          pair = newGooglePair();
          url = await startGoogleLink(sessionOf(account), pair.challenge, GOOGLE_REDIRECT);
        } catch (error) {
          throw new Error((error as { code?: string }).code === 'connect_google_unavailable' ? m.connect_google_failed() : failure(error, 'machine'));
        }
        // Trocada no meio, a conta nova não vê o navegador abrir por um pedido que não é dela.
        if (same()) await openGoogle(url, { verifier: pair.verifier, link: account.name }, m.connect_google_failed());
      } catch (error) {
        if (!same()) return;
        set({ googleWaiting: false });
        throw error;
      }
    },
    unlinkGoogle: () => changeSettings(unlinkServiceGoogle),
    async finishGoogle({ code, error: refusal }) {
      if (!code && !refusal) return 'ignored';
      await get().load();
      let pending: PendingGoogle | null;
      try { pending = await withinVaultTime(takePendingGoogle()); }
      catch { throw new Error(m.connect_error_vault()); }
      return pending ? settleGoogle(pending, code, refusal) : 'ignored';
    },
    leaveEntered: () => set({ entered: null }),
    stopWaitingGoogle: () => set({ googleWaiting: false }),
    async syncAccount() {
      await get().load();
      if (!get().account) return;
      // A liberação lida agora já relê os computadores.
      const known = get().device?.status === 'approved';
      await get().refreshDevices();
      if (known) await get().refreshMachines();
    },
    async refreshEmail() {
      const { account } = get();
      if (!account) return;
      const same = () => get().account?.token === account.token;
      try {
        const email = await accountEmail(account);
        if (same()) set({ email, emailError: '', emailSupported: true });
      } catch (error) {
        if (!same()) return;
        if (statusOf(error) === 401) await dropAccount(m.connect_session_ended());
        else if (statusOf(error) === 404) set({ email: null, emailError: '', emailSupported: false });
        else set({ emailError: failure(error, 'machine') });
      }
    },
    async changeEmail(rawName, password, email) {
      try { await changeAccountEmail(CONNECT_SERVICE_URL, normalizeGuestUser(rawName), password, email.trim()); }
      catch (error) { throw new Error(failure(error, 'email')); }
      if (get().account?.name === normalizeGuestUser(rawName)) void get().refreshEmail();
    },
    async addEmailWithApple(email) {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      const same = () => get().account?.token === account.token;
      try {
        const answer = await requestAppleProof(await startAppleEmail(sessionOf(account)));
        if (!answer || !same()) return false;
        await changeEmailByApple(sessionOf(account), account.name, email.trim(), answer.proof);
      } catch (error) {
        const status = statusOf(error);
        const { code } = error as { code?: string };
        if (status === 401 && code !== 'connect_wrong_code' && code !== 'connect_wrong_password') {
          await sessionEnded(account);
          throw new Error(m.connect_session_ended());
        }
        // A conta já ganhou senha ou e-mail por outro aparelho: a tela relê e volta a pedir a senha.
        if (code === 'connect_wrong_password' && same()) void Promise.all([get().refreshEmail(), get().refreshSettings()]);
        // O endereço recusado não é falha da Apple.
        throw code === 'connect_wrong_password' || [409, 422].includes(status ?? 0) ? new Error(failure(error, 'email')) : appleFailure(error, m.connect_apple_failed());
      }
      if (same()) void get().refreshEmail();
      return same();
    },
    async confirmEmail(rawName, code) {
      try { await confirmAccountEmail(CONNECT_SERVICE_URL, normalizeGuestUser(rawName), code.trim()); }
      catch (error) { throw new Error(failure(error, 'email')); }
      // O e-mail novo pode desfazer o vínculo do Google do antigo.
      if (get().account?.name === normalizeGuestUser(rawName)) await Promise.all([get().refreshEmail(), get().refreshSettings()]);
    },
    async requestReset(rawLogin) {
      const login = normalizeGuestUser(rawLogin);
      try {
        // A senha da convidada mora na máquina do dono: o serviço não tem o que trocar.
        if ((await lookupName(login, CONNECT_SERVICE_URL)).kind === 'guest') throw Object.assign(new Error('guest'), { code: 'guest' });
        await requestPasswordReset(CONNECT_SERVICE_URL, login);
      } catch (error) {
        throw new Error((error as { code?: string }).code === 'guest' ? m.connect_reset_guest() : failure(error, 'reset'));
      }
    },
    async confirmReset(rawLogin, code, newPassword) {
      // A conta guardada é lida antes: lida depois, a leitura atrasada apagaria a que esta troca abre.
      await get().load();
      let reset: Awaited<ReturnType<typeof confirmPasswordReset>>;
      try { reset = await confirmPasswordReset(CONNECT_SERVICE_URL, normalizeGuestUser(rawLogin), code.trim(), newPassword); }
      catch (error) { throw new Error(failure(error, 'reset')); }
      // O que a pessoa digitou pode ser o e-mail: a conta é a do nome devolvido.
      await adopt(reset.account, reset.name, { created: false });
    },
    async signInAnywhere(rawName, password) {
      const name = normalizeGuestUser(rawName);
      let found: Awaited<ReturnType<typeof signInByName>>;
      try { found = await signInByName(name, password, { crypto: syncCrypto, serviceUrl: CONNECT_SERVICE_URL }); }
      catch (error) { throw new Error(failure(error, 'signin')); }
      if (found.kind === 'guest') return { kind: 'guest', host: found.host, servers: found.servers };
      await adopt(found.account, found.name, { created: false });
      return { kind: 'account' };
    },
    async signOut() {
      authTurn++;
      try {
        // O revogado não serve à próxima entrada: guardado, a senha voltaria a ele em vez de pedir a liberação de outro.
        if (get().device?.status === 'revoked') await SecureStore.deleteItemAsync(DEVICE_KEY);
        await SecureStore.deleteItemAsync(KEY);
      } catch { throw new Error(m.connect_error_vault()); }
      signedOut('');
    },
    async endSessions() {
      const { account } = get();
      if (!account) return;
      try { await endAccountSessions(account); }
      catch (error) {
        // 401: esta sessão já tinha acabado, então o pedido cumpriu o que importa aqui.
        if (statusOf(error) !== 401) throw new Error(failure(error, 'machine'));
      }
      await dropAccount(m.connect_sessions_ended());
    },
    async askHelp(question, history) {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      try { return await askServiceHelp(account, question, history, getLocale()); }
      catch (error) {
        if (statusOf(error) === 401) {
          if (get().account?.token === account.token) await dropAccount(m.connect_session_ended());
          throw new Error(m.connect_session_ended());
        }
        throw Object.assign(new Error(failure(error, 'machine')), { code: (error as { code?: string }).code });
      }
    },
    async changePassword(oldPassword, newPassword) {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      try { await changeAccountPassword(account, oldPassword, newPassword); }
      catch (error) { throw new Error(failure(error, 'password')); }
    },
    async requestDeletionCode() {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      try { return await requestServiceDeletionCode(account); }
      catch (error) { throw new Error(failure(error, 'email')); }
    },
    async deleteAccount(proof, beforeLeave) {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      // Outra conta aberta durante o pedido fica: a limpeza é só da que pediu a exclusão.
      const same = () => get().account?.token === account.token;
      try { await deleteServiceAccount(account, proof); }
      catch (error) {
        // 401 sem o motivo de senha, código ou Apple recusados é a sessão deste aparelho que já acabou: sai como nos outros 401.
        if (statusOf(error) === 401 && !['connect_wrong_password', 'connect_wrong_code'].includes((error as { code?: string }).code ?? '')) {
          return sessionEnded(account, beforeLeave);
        }
        throw typeof proof === 'object' && 'apple' in proof ? appleFailure(error, m.connect_apple_failed()) : new Error(failure(error, 'password'));
      }
      if (same()) { await beforeLeave?.(); await dropAccount(m.connect_account_deleted()); }
      return 'deleted';
    },
    async deleteAccountWithApple(beforeLeave) {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      const same = () => get().account?.token === account.token;
      let answer: Awaited<ReturnType<typeof requestAppleProof>>;
      try { answer = await requestAppleProof(await startAppleDeletion(account)); }
      catch (error) {
        if (statusOf(error) === 401) return sessionEnded(account, beforeLeave);
        throw appleFailure(error, m.connect_apple_failed());
      }
      // Trocada com a folha da Apple aberta, a conta nova não pode ser a excluída.
      return answer && same() ? get().deleteAccount({ apple: answer.proof }, beforeLeave) : 'cancelled';
    },
    async refreshMachines() {
      const { account } = get();
      if (!account) return;
      const own = readMachines(account);
      newestMachines = own;
      // Quem espera (o puxar para atualizar) só termina com a leitura mais nova, não com a sua já superada.
      let seen: Promise<void>;
      do { seen = newestMachines; await seen; } while (seen !== newestMachines);
    },
    async enter(machine) {
      const { account, entries } = get();
      const phase = entries[machine.machine_id]?.phase;
      if (!account || phase === 'asking' || phase === 'waiting') return null;
      prefs.remove(removedKey(machine.host));
      // O toque recomeça a contagem das falhas; desligado, a linha passa a dizer que ele entra quando ligar.
      setEntry(machine.machine_id, null);
      return requestEntry(machine);
    },
    removeFromApp(machine) {
      prefs.set(removedKey(machine.host), true);
      dropServers(machine);
      setEntry(machine.machine_id, null);
    },
    forgetServer(server) {
      const host = server.connectHost ?? hostOf(server);
      if (host) prefs.set(removedKey(host), true);
      useServers.getState().remove(server.id);
    },
    async reenter(server) {
      await get().load();
      if (!get().account) return;
      set({ notice: '' });
      await get().refreshMachines();
      const machine = get().machines?.find((candidate) => sameMachine(server, candidate));
      if (!get().account || get().machinesError) return;
      if (!machine) set({ notice: m.connect_reenter_unknown({ name: server.label }) });
      else if (!machine.online) set({ notice: m.connect_reenter_offline({ name: server.label }) });
      else await get().enter(machine);
    },
    async turnOnConnect(server) {
      useServers.getState().enableConnect(server.id);
      const current = useServers.getState().servers.find((s) => s.id === server.id);
      if (!current) return false;
      const upgraded = await upgradeToDevice(current);
      if (upgraded.credential !== 'device') return false;
      useServers.getState().rememberDevice(current.id, upgraded, current);
      return true;
    },
    refreshDevices() {
      // Pedido durante uma leitura pode vir depois de uma aprovação: a leitura em curso é antiga, então relê ao fim.
      // Uma leitura por vez também impede dois registros do mesmo aparelho.
      if (devicesRead) { readAgain = true; return devicesRead; }
      devicesRead = (async () => {
        try {
          do { readAgain = false; await readDevicesOnce(); } while (readAgain);
        } finally {
          devicesRead = null;
        }
      })();
      return devicesRead;
    },
    async answerDevice(deviceId, approve) {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      try { await (approve ? approveAccountDevice : revokeAccountDevice)(sessionOf(account), deviceId); }
      catch (error) { throw new Error(failure(error, 'machine')); }
      await get().refreshDevices();
    },
    async revokeDevices(deviceIds) {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      const results = await Promise.allSettled(deviceIds.map((id) => revokeAccountDevice(sessionOf(account), id)));
      await get().refreshDevices();
      const failed = results.find((result) => result.status === 'rejected');
      if (failed) throw new Error(failure(failed.reason, 'machine'));
    },
    async removeMachine(machine) {
      const { account } = get();
      if (!account) throw new Error(m.connect_session_ended());
      // Já fora da conta, o core devolve como feito: falta só a limpeza daqui.
      try { await removeAccountMachine(sessionOf(account), machine.machine_id); }
      catch (error) {
        if (statusOf(error) === 401) {
          if (get().account?.token === account.token) await dropAccount(m.connect_session_ended());
          throw new Error(m.connect_session_ended());
        }
        throw new Error(failure(error, 'machine'));
      }
      dropServers(machine);
      setEntry(machine.machine_id, null);
      if (get().account?.token !== account.token) return;
      // Já sem ele na lista: se a releitura falhar, a lista antiga o adicionaria de volta.
      set((state) => ({ machines: state.machines?.filter((row) => row.machine_id !== machine.machine_id) ?? null }));
      await get().refreshMachines();
    },
    async refreshSettings() {
      const { account } = get();
      if (!account) return;
      const turn = settingsTurn;
      const same = () => get().account?.token === account.token && turn === settingsTurn;
      try {
        const settings = await accountSettings(sessionOf(account));
        if (same()) set({ settings });
      } catch (error) {
        if (!same()) return;
        if (statusOf(error) === 401) await dropAccount(m.connect_session_ended());
        // Serviço anterior ao ajuste não tem a rota: o interruptor não aparece.
        else if (statusOf(error) !== 404) {
          registrarDiag({ evento: 'connect.settings_failed', nivel: 'aviso', codigo: String(statusOf(error) ?? 'connect_settings_network') });
        }
      }
    },
    setRequireApproval: (on) => changeSettings((session) => setServiceRequireApproval(session, on)),
    async denyDevice(deviceId) {
      const { account, machines: before } = get();
      if (!account) throw new Error(m.connect_session_ended());
      try { await denyAccountDevice(sessionOf(account), deviceId); }
      catch (error) { throw new Error(failure(error, 'machine')); }
      await Promise.all([get().refreshDevices(), get().refreshMachines()]);
      const { machines, machinesError } = get();
      if (get().account?.token !== account.token || !machines || machinesError) return;
      // O computador que saiu junto não pode ficar aberto neste app.
      for (const gone of (before ?? []).filter((row) => !machines.some((machine) => machine.machine_id === row.machine_id))) dropServers(gone);
    },
  };
});
