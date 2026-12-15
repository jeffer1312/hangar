// Login OAuth aberto no navegador: qual servidor o começou, pelo `state`. Fica no aparelho porque o sistema
// costuma matar o app enquanto o navegador está na frente.
import { finishIntegrationOAuth, registrarDiag, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { integrationErrorText } from '../features/integrations/errors';
import { prefs } from './prefs';

const KEY = 'integrations.oauthPending';
// O mesmo prazo do `state` no servidor: depois disso ele recusaria de qualquer jeito.
const TTL_MS = 600_000;

type Entry = { serverId: string; at: number };
type Pending = Record<string, Entry>;

const isEntry = (value: unknown): value is Entry =>
  typeof (value as Entry | null)?.serverId === 'string' && typeof (value as Entry).at === 'number';

function fail(codigo: 'pending_corrupt' | 'state_missing' | 'save_failed', e?: unknown): void {
  registrarDiag({ evento: 'integrations.oauth_pending_failed', nivel: 'aviso', tela: 'integrations', codigo,
    ...(e === undefined ? {} : { detalhe: e instanceof Error ? e.message : String(e) }) });
}

/** Gravação estragada some inteira; entrada fora do formato some sozinha. */
function read(now: number): Pending {
  try {
    const all: unknown = JSON.parse(prefs.getString(KEY) ?? '{}');
    if (!all || typeof all !== 'object' || Array.isArray(all)) throw new Error('not an object');
    const entries = Object.entries(all);
    const valid = entries.filter((pair): pair is [string, Entry] => isEntry(pair[1]));
    if (valid.length < entries.length) fail('pending_corrupt', new Error('malformed entry'));
    return Object.fromEntries(valid.filter(([, entry]) => now - entry.at < TTL_MS));
  } catch (e) {
    fail('pending_corrupt', e);
    return {};
  }
}

// Falha ao gravar não impede abrir o navegador: o retorno chega como login expirado.
function save(all: Pending): void {
  try { prefs.set(KEY, JSON.stringify(all)); } catch (e) { fail('save_failed', e); }
}

/** Só o id do servidor: a senha dele continua só no cofre. */
export function rememberPendingOAuth(authorizeUrl: string, server: Server, now = Date.now()): void {
  let state: string | null = null;
  try { state = new URL(authorizeUrl).searchParams.get('state'); } catch { /* endereço inválido não guarda nada */ }
  if (!state) { fail('state_missing'); return; }
  save({ ...read(now), [state]: { serverId: server.id, at: now } });
}

/** O id do servidor do login, uma vez só; `null` para `state` desconhecido, já usado ou vencido. */
export function takePendingOAuth(state: string, now = Date.now()): string | null {
  const all = read(now);
  const entry = all[state];
  delete all[state];
  save(all);
  return entry?.serverId ?? null;
}

const finished = new Set<(serverId: string) => void>();

/** Avisa quando um servidor respondeu a um retorno: a tela de Integrações dele, ainda montada atrás, relê a lista. */
export function onOAuthFinished(listener: (serverId: string) => void): () => void {
  finished.add(listener);
  return () => { finished.delete(listener); };
}

export type OAuthCallbackResult = { kind: 'done' } | { kind: 'expired' } | { kind: 'failed'; reason: string };

/** Repassa o retorno ao servidor que começou o login; `state` desconhecido, vencido ou de servidor apagado não chama ninguém. */
export async function finishPendingOAuth(params: { state?: string; code?: string; error?: string }, servers: Server[],
  now = Date.now()): Promise<OAuthCallbackResult> {
  const { state, code, error } = params;
  const serverId = state && (code || error) ? takePendingOAuth(state, now) : null;
  const server = servers.find((s) => s.id === serverId);
  if (!state || !server) return { kind: 'expired' };
  const reason = await finishIntegrationOAuth(server, { state, ...(code ? { code } : {}), ...(error ? { error } : {}) })
    .then((ok) => (ok ? null : m.mobile_machines_invalid_response()), integrationErrorText);
  finished.forEach((listener) => listener(server.id));
  return reason === null ? { kind: 'done' } : { kind: 'failed', reason };
}
