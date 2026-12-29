// Conta do Connect e entrada de aparelho. O `secret` vai direto à máquina e ao serviço só o hash
// dele: isso protege de um serviço honesto que vaze. Um serviço desonesto pode pré-aprovar bilhetes:
// limite aceito em docs/decisoes/plataforma.md ("Confiança na conta").
import { probeServerResponse } from './api';
import { apiEnv, type EventSourceLike } from './apiEnv';
import { errorClass, registrar as registrarDiag } from './diag';
import { SERVIDOR_CANDIDATO } from './esfriamento';
import { normalizeGuestUser } from './guests';
import { sha256Hex } from './hmac';
import { isLocalMachineUrl, isOwnMachine, normalizeMachineUrl, readMachineIdentity } from './machineImport';
import { baseOf, readConnectUrl } from './rota';
import type { Server } from './servers';
import { syncSignIn, type SyncCrypto } from './syncLogin';

export const CONNECT_SERVICE_URL = 'https://connect.hangar.dev.br';

const REQUEST_TIMEOUT_MS = 15_000;
const APPROVAL_POLL_MS = 3000;
// O pedido pendente expira neste prazo na máquina (`PENDING_TTL`).
const APPROVAL_WINDOW_MS = 10 * 60_000;

/** Credencial deste aparelho na conta (`POST /v1/devices`); vai ao serviço, nunca à máquina. */
export interface AccountDeviceKey { id: string; secret: string }
/** `name`: nome canônico devolvido por `POST /v1/sessions` (serviço antigo não manda). */
export interface AccountSession { serviceUrl: string; token: string; name?: string; device?: AccountDeviceKey }
/** `last_seen` (segundos) e `city`: serviço antigo não manda. */
/** `device_status` `pending`: o computador ainda espera a liberação da conta; serviço antigo não manda. */
export interface ConnectMachine { machine_id: string; name: string; host: string; online: boolean; last_seen?: number | null; city?: string | null; device_status?: string | null }
export type AccountDeviceStatus = 'pending' | 'approved' | 'revoked';
/** Linha de `GET /v1/devices`; tempos em segundos. `install_code`: o mesmo código que o celular mostra (`installCode`),
 *  pronto do serviço, que nunca manda o `install_id`; ausente em serviço antigo ou aparelho sem identificador. */
export interface AccountDevice {
  device_id: string; name: string; status: AccountDeviceStatus; created_at: number; approved_at: number | null; revoked_at: number | null;
  install_code?: string | null;
  /** `machine` (PC da conta) ou `device`; serviço antigo não manda e todo mundo é aparelho. */
  kind?: string;
  /** Último pedido do aparelho ao serviço, cidade aproximada do endereço dele e emulador pelo nome; serviço antigo não manda. */
  last_used?: number | null; city?: string | null; test?: boolean | null;
  /** Entrou sozinho, pela prova do e-mail; `login`: o PC e o app dele têm o mesmo. Serviço antigo não manda. */
  self_approved?: boolean | null; login?: string | null;
}
/** Entrada pelo código do e-mail ou pelo Google. `created`: o e-mail ainda não tinha conta. */
export interface SignedIn { account: AccountSession; name: string; created: boolean }
/** Google ou Apple que abre esta conta. `removable: false`: sem ele a conta ficaria sem entrada, ou o e-mail dela a abriria de qualquer jeito. */
export interface LinkedLogin { email: string; removable: boolean }
/** `google_available` e `apple_available`: o serviço tem o vínculo (serviço antigo não manda). */
export interface AccountSettings {
  require_approval: boolean; has_password: boolean;
  google_available: boolean; google: LinkedLogin | null;
  apple_available: boolean; apple: LinkedLogin | null;
}
/** O que a Apple entrega ao app para um `nonce` do serviço; quem confere é ele. */
export interface AppleProof { identityToken: string; authorizationCode: string }

const fail = (code: string, status?: number, fromService = false) => Object.assign(new Error(code), { code, status }, fromService ? { fromService } : {});
const record = (value: unknown): Record<string, unknown> => (value && typeof value === 'object' && !Array.isArray(value)
  ? value as Record<string, unknown> : {});
const filled = (value: unknown): value is string => typeof value === 'string' && !!value;
const STATUSES: readonly unknown[] = ['pending', 'approved', 'revoked'];
// Motivos do erro do serviço que a tela explica; qualquer outro vira o genérico.
const REASONS: readonly unknown[] = ['device_required', 'device_pending', 'device_revoked', 'email_taken', 'email_invalid', 'email_unavailable',
  'wrong_password', 'email_unconfirmed', 'help_limit', 'help_unavailable',
  'wrong_code', 'google_unavailable', 'same_login', 'apple_unavailable', 'apple_email_has_account'];

async function request(base: string, path: string, init: RequestInit): Promise<unknown> {
  // A senha da conta passa por aqui: http só em loopback, que é o caso dos testes.
  if (new URL(base).protocol !== 'https:' && !isLocalMachineUrl(base)) throw fail('connect_service_insecure');
  const response = await fetch(`${base.replace(/\/+$/, '')}${path}`, {
    ...init,
    headers: { 'Content-Type': 'application/json', ...init.headers },
    signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS), redirect: 'error', credentials: 'omit',
  });
  if (!response.ok) {
    // Do corpo do erro só sai o motivo conhecido, nunca o texto: ele pode ecoar o que recebeu.
    const body = record(await response.json().catch(() => undefined));
    // `fromService`: o corpo é o `{"error", "reason"}` do serviço (reason nulo inclusive), não o de um proxy no caminho.
    throw fail(REASONS.includes(body.reason) ? `connect_${String(body.reason)}` : 'connect_request_failed', response.status,
      typeof body.error === 'string' && 'reason' in body);
  }
  const text = response.status === 204 ? '' : await response.text();
  // Só o 202 do e-mail e da recuperação e o 204 vêm sem corpo; 200 vazio é resposta fora do contrato.
  if (!text && (response.status === 202 || response.status === 204)) return null;
  try { return JSON.parse(text) as unknown; }
  catch { throw fail('connect_response_invalid', response.status); }
}

const post = (base: string, path: string, body: unknown, headers?: Record<string, string>) =>
  request(base, path, { method: 'POST', body: JSON.stringify(body), headers });

const auth = ({ token, device }: AccountSession): Record<string, string> => ({
  Authorization: `Bearer ${token}`, ...(device ? { 'X-Hangar-Device': device.id, 'X-Hangar-Device-Secret': device.secret } : {}),
});

/** Registra este aparelho na conta: quem acabou de provar o e-mail entra liberado, os outros esperam a liberação. */
export async function registerDevice(session: AccountSession, name: string, installId?: string):
  Promise<{ device: AccountDeviceKey; status: AccountDeviceStatus }> {
  const { device_id: id, device_secret: secret, status } = record(await post(session.serviceUrl, '/v1/devices',
    { name, ...(installId ? { install_id: installId } : {}) }, auth(session)));
  if (!filled(id) || !filled(secret)) throw fail('connect_response_invalid');
  return { device: { id, secret }, status: status === 'approved' ? 'approved' : 'pending' };
}

/** Status deste aparelho na conta. 404 = pedido vencido ou desconhecido: registrar de novo. */
export async function deviceStatus(session: AccountSession & { device: AccountDeviceKey }): Promise<AccountDeviceStatus> {
  const { status } = record(await request(session.serviceUrl, `/v1/devices/${encodeURIComponent(session.device.id)}`, { headers: auth(session) }));
  if (!STATUSES.includes(status)) throw fail('connect_response_invalid');
  return status as AccountDeviceStatus;
}

const when = (value: unknown) => typeof value === 'number' && Number.isFinite(value);
const optional = (value: unknown, type: 'string' | 'number' | 'boolean') => value === undefined || value === null || typeof value === type;

/** Aparelhos da conta; só responde a aparelho liberado. */
export async function listAccountDevices(session: AccountSession): Promise<AccountDevice[]> {
  const rows = await request(session.serviceUrl, '/v1/devices', { headers: auth(session) });
  const valid = (item: unknown): item is AccountDevice => {
    const row = record(item);
    return filled(row.device_id) && typeof row.name === 'string' && STATUSES.includes(row.status) && when(row.created_at)
      && (row.approved_at === null || when(row.approved_at)) && (row.revoked_at === null || when(row.revoked_at))
      && optional(row.install_code, 'string') && optional(row.city, 'string') && (optional(row.last_used, 'number') && (row.last_used == null || when(row.last_used)))
      && optional(row.test, 'boolean') && optional(row.self_approved, 'boolean') && optional(row.login, 'string');
  };
  if (!Array.isArray(rows) || !rows.every(valid)) throw fail('connect_response_invalid');
  return rows;
}

export async function approveAccountDevice(session: AccountSession, id: string): Promise<void> {
  await post(session.serviceUrl, `/v1/devices/${encodeURIComponent(id)}/approve`, {}, auth(session));
}

/** Recusa o pendente ou tira o acesso do liberado, em todas as máquinas da conta. */
export async function revokeAccountDevice(session: AccountSession, id: string): Promise<void> {
  await request(session.serviceUrl, `/v1/devices/${encodeURIComponent(id)}`, { method: 'DELETE', headers: auth(session) });
}

/** Tira o computador da conta: a chave dele deixa de valer e ele some da lista de todos os aparelhos. Já fora da conta
 *  conta como feito; erro `connect_machine_remove_unavailable` quando o 404 não veio do serviço. */
export async function removeAccountMachine(session: AccountSession, machineId: string): Promise<void> {
  try {
    await request(session.serviceUrl, `/v1/machines/${encodeURIComponent(machineId)}`, { method: 'DELETE', headers: auth(session) });
  } catch (error) {
    // Só o 404 do próprio serviço diz que a máquina já saiu; o de quem está no caminho não diz nada sobre a conta.
    const { status, fromService } = error as { status?: number; fromService?: boolean };
    if (status !== 404) throw error;
    if (!fromService) throw fail('connect_machine_remove_unavailable', 404);
  }
}

async function accountSession(serviceUrl: string, path: string, body: Record<string, string>): Promise<AccountSession> {
  const { token, name } = record(await post(serviceUrl, path, body));
  if (!filled(token)) throw fail('connect_response_invalid');
  return { serviceUrl, token, ...(filled(name) ? { name } : {}) };
}

/** Com `email`, ele nasce pendente e o serviço manda o código; 422 `connect_email_invalid`, 409 `connect_email_taken`. */
export function signUp(serviceUrl: string, name: string, password: string, email?: string): Promise<AccountSession> {
  return accountSession(serviceUrl, '/v1/accounts', { name, password, ...(email ? { email } : {}) });
}

/** `name`: nome da conta ou e-mail confirmado. */
export function signIn(serviceUrl: string, name: string, password: string): Promise<AccountSession> {
  return accountSession(serviceUrl, '/v1/sessions', { name, password });
}

/** Manda o código de entrada e devolve o pedido, que a confirmação repete. A resposta é a mesma exista ou não a conta;
 *  404 = serviço sem esta entrada. Erros: `connect_too_many_attempts`, `connect_email_invalid`, `connect_email_unavailable`. */
export async function requestLoginCode(serviceUrl: string, email: string): Promise<string> {
  const { request_id: id } = record(await proving(() => post(serviceUrl, '/v1/login/email', { email })));
  if (!filled(id)) throw fail('connect_response_invalid');
  return id;
}

async function signedIn(serviceUrl: string, path: string, body: Record<string, string>): Promise<SignedIn> {
  const { token, name, created } = record(await proving(() => post(serviceUrl, path, body), 'connect_code_mismatch'));
  if (!filled(token) || !filled(name)) throw fail('connect_response_invalid');
  return { account: { serviceUrl, token, name }, name, created: created === true };
}

/** `connect_code_mismatch`: errado, vencido ou de outro pedido. */
export function confirmLoginCode(serviceUrl: string, requestId: string, email: string, code: string): Promise<SignedIn> {
  return signedIn(serviceUrl, '/v1/login/email/confirm', { request_id: requestId, email, code });
}

/** Endereço do Google para abrir no navegador. `challenge`: SHA-256 em base64url do segredo que `finishGoogleLogin` mostra. */
export function startGoogleLogin(serviceUrl: string, challenge: string, redirect: string): Promise<string> {
  return googleAddress(() => post(serviceUrl, '/v1/login/google', { challenge, redirect }));
}

async function googleAddress(start: () => Promise<unknown>): Promise<string> {
  const { url } = record(await proving(start));
  if (!filled(url) || !url.startsWith('https://accounts.google.com/')) throw fail('connect_response_invalid');
  return url;
}

export function finishGoogleLogin(serviceUrl: string, code: string, verifier: string): Promise<SignedIn> {
  return signedIn(serviceUrl, '/v1/login/google/finish', { code, verifier });
}

async function appleNonce(start: () => Promise<unknown>): Promise<string> {
  const { nonce } = record(await proving(start));
  if (!filled(nonce)) throw fail('connect_response_invalid');
  return nonce;
}

const appleBody = ({ identityToken, authorizationCode }: AppleProof) => ({ identity_token: identityToken, authorization_code: authorizationCode });

/** `nonce` que vai cru no pedido à Apple. `connect_apple_unavailable`: serviço sem a chave; 404: serviço anterior a esta entrada. */
export function startAppleLogin(serviceUrl: string): Promise<string> {
  return appleNonce(() => post(serviceUrl, '/v1/login/apple', {}));
}

/** `connect_apple_email_has_account`: o e-mail já é de uma conta, e a Apple não prova que ela é da mesma pessoa. */
export function finishAppleLogin(serviceUrl: string, proof: AppleProof): Promise<SignedIn> {
  return signedIn(serviceUrl, '/v1/login/apple/finish', appleBody(proof));
}

const linkedLogin = (raw: unknown): LinkedLogin | null => {
  const { email, removable } = record(raw);
  return filled(email) ? { email, removable: removable === true } : null;
};

const settingsOf = (raw: unknown): AccountSettings => {
  const { require_approval: approval, has_password: password, google_available: google, apple_available: apple, ...linked } = record(raw);
  if (typeof approval !== 'boolean' || typeof password !== 'boolean') throw fail('connect_response_invalid');
  return { require_approval: approval, has_password: password, google_available: google === true, google: linkedLogin(linked.google),
    apple_available: apple === true, apple: linkedLogin(linked.apple) };
};

/** Só responde a aparelho liberado. */
export async function accountSettings(session: AccountSession): Promise<AccountSettings> {
  return settingsOf(await request(session.serviceUrl, '/v1/accounts/settings', { headers: auth(session) }));
}

export async function setRequireApproval(session: AccountSession, on: boolean): Promise<AccountSettings> {
  return settingsOf(await request(session.serviceUrl, '/v1/accounts/settings',
    { method: 'PUT', body: JSON.stringify({ require_approval: on }), headers: auth(session) }));
}

/** Vincula um Google à conta aberta, como `startGoogleLogin`; só aparelho liberado. */
export function startGoogleLink(session: AccountSession, challenge: string, redirect: string): Promise<string> {
  return googleAddress(() => post(session.serviceUrl, '/v1/accounts/google', { challenge, redirect }, auth(session)));
}

/** `taken`: o e-mail do Google ou da Apple que já abre outra conta com computadores, e nada mudou. */
export type LinkResult = { taken: string } | { settings: AccountSettings };

async function finishLink(session: AccountSession, path: string, body: Record<string, string>): Promise<LinkResult> {
  const answer = await proving(() => post(session.serviceUrl, path, body, auth(session)));
  const { taken } = record(answer);
  return filled(taken) ? { taken } : { settings: settingsOf(answer) };
}

export function finishGoogleLink(session: AccountSession, code: string, verifier: string): Promise<LinkResult> {
  return finishLink(session, '/v1/accounts/google/finish', { code, verifier });
}

export async function unlinkGoogle(session: AccountSession): Promise<AccountSettings> {
  return settingsOf(await request(session.serviceUrl, '/v1/accounts/google', { method: 'DELETE', headers: auth(session) }));
}

/** Vincula uma Apple à conta aberta, como `startAppleLogin`; só aparelho liberado. */
export function startAppleLink(session: AccountSession): Promise<string> {
  return appleNonce(() => post(session.serviceUrl, '/v1/accounts/apple', {}, auth(session)));
}

export function finishAppleLink(session: AccountSession, proof: AppleProof): Promise<LinkResult> {
  return finishLink(session, '/v1/accounts/apple/finish', appleBody(proof));
}

export async function unlinkApple(session: AccountSession): Promise<AccountSettings> {
  return settingsOf(await request(session.serviceUrl, '/v1/accounts/apple', { method: 'DELETE', headers: auth(session) }));
}

/** "Não fui eu": tira o aparelho, o que entrou no mesmo login e o que esses liberaram. `connect_same_login` se for o de quem pede. */
export async function denyAccountDevice(session: AccountSession, id: string): Promise<void> {
  await post(session.serviceUrl, `/v1/devices/${encodeURIComponent(id)}/deny`, {}, auth(session));
}

/** Código que apaga a conta sem senha; devolve o pedido para `deleteAccount`. */
export async function requestDeletionCode(session: AccountSession): Promise<string> {
  const { request_id: id } = record(await request(session.serviceUrl, '/v1/accounts/deletion-code', { method: 'POST', headers: auth(session) }));
  if (!filled(id)) throw fail('connect_response_invalid');
  return id;
}

/** `nonce` para excluir a conta que só entra pela Apple; a prova vai em `deleteAccount`. */
export function startAppleDeletion(session: AccountSession): Promise<string> {
  return appleNonce(() => post(session.serviceUrl, '/v1/accounts/deletion-apple', {}, auth(session)));
}

/** E-mail confirmado da conta e o que ainda espera o código. */
export interface AccountEmail { email: string | null; pending: string | null }

// Prova recusada (senha ou código) e limite têm código próprio; rede não vira prova recusada.
async function proving<T>(call: () => Promise<T>, refused?: string): Promise<T> {
  try {
    return await overNetwork(call);
  } catch (error) {
    const status = (error as { status?: number }).status;
    if (status === 401 && refused) throw fail(refused, 401);
    if (status === 429) throw fail('connect_too_many_attempts', 429);
    throw error;
  }
}

/** Com a sessão da conta (ou a chave de uma máquina aprovada). */
export async function accountEmail(session: AccountSession): Promise<AccountEmail> {
  const { email, pending } = record(await request(session.serviceUrl, '/v1/accounts/email', { headers: auth(session) }));
  const nullable = (value: unknown): value is string | null => value === null || filled(value);
  if (!nullable(email) || !nullable(pending)) throw fail('connect_response_invalid');
  return { email, pending };
}

/** Fala anterior da conversa com a Ajuda. */
export interface HelpTurn { role: 'user' | 'assistant'; text: string }
// Tetos do serviço: acima deles ele recusa a pergunta inteira. Fala comprida ele mesmo corta.
export const HELP_QUESTION_MAX = 1000;
const HELP_HISTORY_MAX = 6;

/** Pergunta digitada à Ajuda. Só a conta com e-mail confirmado pergunta: `connect_email_unconfirmed`,
 *  `connect_help_limit` (acabaram as do dia), `connect_help_unavailable`. */
export async function askHelp(session: AccountSession, question: string, history: HelpTurn[], locale: string): Promise<string> {
  const { answer } = record(await overNetwork(() => post(session.serviceUrl, '/v1/help', { question, history: history.slice(-HELP_HISTORY_MAX), locale }, auth(session))));
  if (!filled(answer)) throw fail('connect_response_invalid');
  return answer;
}

/** A senha autentica, não o token: token roubado não troca o e-mail. O novo fica pendente até o código; o confirmado
 *  antigo segue valendo. Erros: `credentials_mismatch`, `connect_email_invalid`, `connect_email_unavailable`. */
export async function changeEmail(serviceUrl: string, name: string, password: string, email: string): Promise<void> {
  await proving(() => request(serviceUrl, '/v1/accounts/email', { method: 'PUT', body: JSON.stringify({ name, password, email }) }),
    'credentials_mismatch');
}

/** `nonce` para cadastrar o e-mail da conta que só a Apple abre; a prova vai em `changeEmailByApple`. */
export function startAppleEmail(session: AccountSession): Promise<string> {
  return appleNonce(() => post(session.serviceUrl, '/v1/accounts/email-apple', {}, auth(session)));
}

/** `changeEmail` na conta que só a Apple abre. */
export async function changeEmailByApple(session: AccountSession, name: string, email: string, proof: AppleProof): Promise<void> {
  await proving(() => request(session.serviceUrl, '/v1/accounts/email', { method: 'PUT', body: JSON.stringify({ name, email, apple: appleBody(proof) }), headers: auth(session) }));
}

/** Erros: `connect_code_mismatch` (errado ou vencido), `connect_email_taken` (outra conta já o confirmou). */
export async function confirmEmail(serviceUrl: string, name: string, code: string): Promise<void> {
  await proving(() => post(serviceUrl, '/v1/accounts/email/confirm', { name, code }), 'connect_code_mismatch');
}

/** `login`: nome da conta ou e-mail confirmado. A resposta é a mesma exista ou não a conta. */
export async function requestPasswordReset(serviceUrl: string, login: string): Promise<void> {
  await proving(() => post(serviceUrl, '/v1/accounts/password-reset', { login }));
}

/** Troca a senha pelo código e já entra, como o login. As outras sessões da conta acabam. */
export async function confirmPasswordReset(serviceUrl: string, login: string, code: string, newPassword: string):
  Promise<{ account: AccountSession; name: string }> {
  const { token, name } = record(await proving(() => post(serviceUrl, '/v1/accounts/password-reset/confirm',
    { login, code, new_password: newPassword }), 'connect_code_mismatch'));
  if (!filled(token) || !filled(name)) throw fail('connect_response_invalid');
  return { account: { serviceUrl, token }, name };
}

export type NameLookup = { kind: 'account' } | { kind: 'guest'; hosts: string[] } | { kind: 'none' };
export type SignInResult = { kind: 'account'; account: AccountSession; name: string } | { kind: 'guest'; host: string; servers: Server[] };
export interface SignInDeps { crypto: SyncCrypto; serviceUrl?: string }

const CONNECT_HOST_SUFFIX = '.hangar.dev.br';
const HOSTNAME = /^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+$/;

// Pedido que nem chegou a ter resposta é rede, e a tela não pode tratá-lo como senha errada.
async function overNetwork<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    if (typeof (error as { code?: unknown }).code === 'string') throw error;
    throw fail('network_failed');
  }
}

/** Pergunta ao serviço só o nome: diz se é conta, convidado (com as máquinas que guardam o cofre dele) ou nada. */
export async function lookupName(name: string, serviceUrl = CONNECT_SERVICE_URL): Promise<NameLookup> {
  let answer: Record<string, unknown>;
  try {
    answer = record(await overNetwork(() => post(serviceUrl, '/v1/lookup', { name: normalizeGuestUser(name) })));
  } catch (error) {
    // Serviço anterior ao diretório de convidados: só conhece conta.
    if ((error as { status?: number }).status === 404) return { kind: 'account' };
    if ((error as { status?: number }).status === 429) throw fail('connect_too_many_attempts', 429);
    throw error;
  }
  const { kind, hosts } = answer;
  if (kind === 'account' || kind === 'none') return { kind };
  if (kind !== 'guest' || !Array.isArray(hosts) || !hosts.length
    || !hosts.every((host) => typeof host === 'string' && HOSTNAME.test(host))) throw fail('connect_response_invalid');
  return { kind: 'guest', hosts };
}

/**
 * Entrada pelo campo único "conta, e-mail ou usuário". A senha da convidada nunca vai ao serviço: ele só recebe o nome,
 * e o login dela roda numa máquina de cada vez, parando na primeira que aceita.
 * Erros com `code`: `credentials_mismatch` (nome desconhecido ou senha recusada em todas), `network_failed`,
 * `connect_too_many_attempts`/`sync_too_many_attempts` e os demais de `signIn`/`syncSignIn`.
 */
export async function signInAnywhere(name: string, password: string, deps: SignInDeps): Promise<SignInResult> {
  const serviceUrl = deps.serviceUrl ?? CONNECT_SERVICE_URL;
  const user = normalizeGuestUser(name);
  const found = await lookupName(user, serviceUrl);
  if (found.kind === 'none') throw fail('credentials_mismatch');
  if (found.kind === 'account') {
    try {
      const account = await overNetwork(() => signIn(serviceUrl, user, password));
      return { kind: 'account', account, name: account.name ?? user };
    } catch (error) {
      if ((error as { status?: number }).status === 401) throw fail('credentials_mismatch', 401);
      throw error;
    }
  }
  // A senha derivada da convidada vai a cada máquina: o serviço não pode apontar uma de fora do Connect.
  if (!found.hosts.every((host) => host.endsWith(CONNECT_HOST_SUFFIX))) throw fail('connect_response_invalid');
  const failures: Error[] = [];
  for (const host of found.hosts) {
    try {
      return { kind: 'guest', host, servers: await syncSignIn(`https://${host}`, user, password, deps.crypto) };
    } catch (error) {
      failures.push(error as Error);
    }
  }
  const codes = failures.map((error) => (error as { code?: unknown }).code);
  // Máquina fora do ar pode ser justamente a que aceitaria a senha: só "não confere" quando todas recusaram.
  const other = failures.find((_, i) => codes[i] !== 'credentials_mismatch' && codes[i] !== 'sync_too_many_attempts');
  if (other) throw other;
  if (codes.includes('sync_too_many_attempts')) throw fail('sync_too_many_attempts', 429);
  throw fail('credentials_mismatch', 401);
}

export async function listMachines(session: AccountSession): Promise<ConnectMachine[]> {
  // A credencial do aparelho vai junto: o serviço marca o uso e a cidade dele.
  const machines = await request(session.serviceUrl, '/v1/machines', { headers: auth(session) });
  const valid = (item: unknown): item is ConnectMachine => {
    const { machine_id: id, name, host, online, last_seen: seen, city } = record(item);
    return filled(id) && filled(name) && filled(host) && typeof online === 'boolean'
      && optional(seen, 'number') && (seen == null || when(seen)) && optional(city, 'string');
  };
  if (!Array.isArray(machines) || !machines.every(valid)) throw fail('connect_response_invalid');
  return machines;
}

/** Aviso `online` de `GET /v1/machines/events`: o túnel de uma máquina da conta acabou de entrar no Connect. */
export interface MachineOnlineEvent { machine_id: string; host: string }

/** Avisos das máquinas da conta. Só o token da conta vale aqui: a chave de máquina recebe 401. */
export function openMachineEvents(session: AccountSession): EventSourceLike {
  if (new URL(session.serviceUrl).protocol !== 'https:' && !isLocalMachineUrl(session.serviceUrl)) throw fail('connect_service_insecure');
  return apiEnv().createEventSource(`${session.serviceUrl.replace(/\/+$/, '')}/v1/machines/events`,
    { withCredentials: false, headers: { Authorization: `Bearer ${session.token}` } });
}

/** Torto = `null`. */
export function parseMachineOnline(data: string): MachineOnlineEvent | null {
  let raw: Record<string, unknown>;
  try { raw = record(JSON.parse(data)); } catch { return null; }
  const { machine_id: id, host } = raw;
  return filled(id) && typeof host === 'string' && HOSTNAME.test(host) ? { machine_id: id, host } : null;
}

/** Encerra todas as sessões da conta, inclusive a deste aparelho. */
export async function endAccountSessions(session: AccountSession): Promise<void> {
  await request(session.serviceUrl, '/v1/sessions', { method: 'DELETE', headers: { Authorization: `Bearer ${session.token}` } });
}

/** Troca a senha. As outras sessões acabam, e a deste aparelho continua valendo. */
export async function changeAccountPassword(session: AccountSession, oldPassword: string, newPassword: string): Promise<void> {
  await post(session.serviceUrl, '/v1/accounts/password', { old_password: oldPassword, new_password: newPassword },
    auth(session));
}

/** Prova de que é o dono: a senha, o código de `requestDeletionCode` ou a Apple, com o `nonce` de `startAppleDeletion`. */
export type AccountDeletionProof = string | { requestId: string; code: string } | { apple: AppleProof };

/** Exclui a conta no serviço. */
export async function deleteAccount(session: AccountSession, proof: AccountDeletionProof): Promise<void> {
  const body = typeof proof === 'string' ? { password: proof } : 'apple' in proof ? { apple: appleBody(proof.apple) }
    : { email_code: { request_id: proof.requestId, code: proof.code } };
  await request(session.serviceUrl, '/v1/accounts', { method: 'DELETE', body: JSON.stringify(body), headers: auth(session) });
}

// Sem gerador seguro falha: com `Math.random` o serviço, que tem o hash, conseguiria achar o segredo.
export function newSecret(): string {
  if (globalThis.crypto?.getRandomValues) {
    const bytes = globalThis.crypto.getRandomValues(new Uint8Array(32));
    return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
  }
  const secret = apiEnv().secureRandom?.();
  if (!secret) throw fail('connect_secure_random_unavailable');
  return secret;
}

function machineUrl(raw: unknown, host: string): string {
  const url = filled(raw) ? normalizeMachineUrl(raw) : '';
  if (!url.startsWith('https:') || new URL(url).hostname !== host) throw fail('connect_response_invalid');
  return url;
}

async function waitForApproval(base: string, deviceId: string, secret: string, onPending: () => void): Promise<string> {
  const deadline = Date.now() + APPROVAL_WINDOW_MS;
  // A primeira consulta sai na hora: bilhete pré-aprovado pela conta já entrega o token, sem espera nem aviso.
  for (let polls = 0; Date.now() < deadline; polls++) {
    if (polls === 1) onPending();
    if (polls > 0) await new Promise((resolve) => setTimeout(resolve, APPROVAL_POLL_MS));
    let answer: Record<string, unknown>;
    try {
      answer = record(await post(base, '/api/connect/redeem/status', { device_id: deviceId, secret }));
    } catch (error) {
      // Rede ou máquina instável não é recusa: a aprovação pode chegar logo depois.
      const status = (error as { status?: number }).status;
      if (status !== undefined && status < 500 && status !== 429) throw error;
      continue;
    }
    if (answer.status === 'denied') throw fail('connect_device_denied');
    if (answer.status === 'approved') {
      // O token sai uma vez só: aprovado sem ele é entrega perdida, e esperar não o traz de volta.
      if (!filled(answer.token)) throw fail('connect_token_lost');
      return answer.token;
    }
    if (answer.status !== 'pending') throw fail('connect_response_invalid');
  }
  throw fail('connect_approval_expired');
}

/** Pede a entrada do aparelho na máquina. Liberado na conta, o bilhete já sai aprovado; senão (máquina antiga) espera
 *  a aprovação nela, e `onPending` avisa uma vez que ela foi pedida. */
export async function addMachine(session: AccountSession, machine: ConnectMachine, deviceName: string, onPending: () => void,
  installId?: string): Promise<Server> {
  const secret = newSecret();
  const verifier = sha256Hex(new TextEncoder().encode(secret));
  const ticket = record(await post(session.serviceUrl, `/v1/machines/${encodeURIComponent(machine.machine_id)}/devices`,
    { device_name: deviceName, verifier }, auth(session)));
  const url = machineUrl(ticket.url, machine.host);
  const base = baseOf({ id: SERVIDOR_CANDIDATO, label: machine.name, baseUrl: url, token: '' });
  const { device_id: deviceId } = record(await post(base, '/api/connect/redeem',
    { ticket: ticket.ticket, signature: ticket.signature, secret, device_name: deviceName, ...(installId ? { install_id: installId } : {}) }));
  if (!filled(deviceId)) throw fail('connect_response_invalid');
  const token = await waitForApproval(base, deviceId, secret, onPending);
  const server: Server = { id: machine.machine_id, label: machine.name, baseUrl: url, token, credential: 'device', deviceId };
  try {
    const lan = await readMachineIdentity({ ...server, id: SERVIDOR_CANDIDATO }, { redirect: 'error' });
    return { ...server, lan, ...(lan.id ? { connect: { url, id: lan.id } } : {}) };
  } catch (error) {
    // O token já foi entregue e não sai de novo: sem a identidade a entrada ainda vale, e a rota a aprende depois.
    registrarDiag({ evento: 'connect.identidade_falhou', nivel: 'aviso', codigo: error instanceof Error ? error.name : 'erro', classe: errorClass(error) }, url);
    return server;
  }
}

async function enroll(server: Server): Promise<Server> {
  if (!await readConnectUrl(server)) return server;
  const identity = apiEnv().deviceIdentity?.();
  const name = (apiEnv().deviceName?.()?.trim() || `Hangar ${identity?.kind ?? 'app'}`).slice(0, 64);
  // A mesma instalação pedindo de novo volta à entrada dela na máquina, em vez de somar outra.
  const response = await probeServerResponse(server, '/api/connect/devices/self', {
    method: 'POST', body: JSON.stringify({ device_name: name, ...(identity ? { install_id: identity.id } : {}) }), redirect: 'error',
  });
  if (!response.ok) throw fail('connect_enroll_failed', response.status);
  const { device_id: deviceId, token } = record(await response.json());
  if (!filled(deviceId) || !filled(token)) throw fail('connect_response_invalid');
  // A senha fica guardada: 401 temporário do aparelho volta a ela em vez de perder a máquina.
  return { ...server, ownerToken: server.token, token, credential: 'device', deviceId };
}

const upgrades = new Map<string, Promise<Server>>();

/**
 * Troca a senha do dono por credencial de aparelho quando a máquina tem Connect. O token novo vale
 * também na rede local e no Tailscale. Nunca rejeita: falha mantém a senha, e sem Connect nada muda.
 */
export function upgradeToDevice(server: Server): Promise<Server> {
  if (server.credential === 'device' || server.connectOff || !isOwnMachine(server)) return Promise.resolve(server);
  const pending = upgrades.get(server.id);
  if (pending) return pending;
  const upgrade = enroll(server).catch((error: unknown) => {
    const code = (error as { code?: unknown }).code;
    registrarDiag({ evento: 'connect.aparelho_falhou', nivel: 'aviso', codigo: typeof code === 'string' ? code : 'erro' }, server.baseUrl);
    return server;
  }).finally(() => { upgrades.delete(server.id); });
  upgrades.set(server.id, upgrade);
  return upgrade;
}
