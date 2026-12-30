// O cadastro de uma máquina em outra (`/api/peers`), pelo aparelho que conhece as duas.
import { comTeto, lerErro, probeServerResponse } from './api';
import { isLocalMachineUrl, normalizeMachineUrl } from './machineImport';
import type { Server } from './servers';
import * as m from './paraglide/messages';

export type MachinePeer = { id: string; base_url: string; enabled: boolean };
export type MachineReach = { loopback: boolean; bind: string; enderecos: { tipo: 'nesta_maquina' | 'rede_local' | 'tailscale' | 'publico'; url: string; estado: string; tempo_ms: number | null; motivo: string }[] };

const object = (value: unknown): value is Record<string, unknown> => !!value && typeof value === 'object' && !Array.isArray(value);
const duration = (value: unknown) => value === null || (typeof value === 'number' && Number.isFinite(value) && value >= 0);
const invalid = () => new Error(m.mobile_machines_invalid_response());

export const validMachineIdentifier = (value: string) => value === '' || /^[a-z0-9][a-z0-9_-]{0,31}$/.test(value);

export function ensureActive(signal: AbortSignal) {
  if (signal.aborted) throw Object.assign(new Error('cancelled'), { name: 'AbortError' });
}

/** `normalizeMachineUrl` com a frase da tela. */
export function checkedMachineUrl(raw: string): string {
  try { return normalizeMachineUrl(raw); }
  catch { throw new Error(m.mobile_machines_invalid_url()); }
}

export async function machineRequest(server: Server, path: string, signal: AbortSignal, method = 'GET', body?: unknown, timeout = 15_000): Promise<unknown> {
  ensureActive(signal);
  const response = await probeServerResponse(server, path, {
    method, signal: comTeto(signal, timeout), ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  if (!response.ok) {
    const { msg, code } = await lerErro(response);
    throw Object.assign(new Error(`${response.status}: ${msg}`), { status: response.status, ...(code ? { code } : {}) });
  }
  let value: unknown;
  try { value = await response.json(); }
  catch (error) {
    ensureActive(signal);
    if (error instanceof SyntaxError) throw invalid();
    throw error;
  }
  ensureActive(signal);
  return value;
}

export function parseMachinePeers(value: unknown): MachinePeer[] {
  if (!Array.isArray(value) || !value.every((p) => object(p) && typeof p.id === 'string' && validMachineIdentifier(p.id) && !!p.id
    && typeof p.base_url === 'string' && (p.enabled === undefined || typeof p.enabled === 'boolean'))) throw invalid();
  // O token da listagem é uma máscara, nunca uma credencial utilizável.
  return value.map((p) => ({ id: p.id, base_url: checkedMachineUrl(p.base_url), enabled: p.enabled !== false }));
}

export async function readMachinePeers(server: Server, signal: AbortSignal): Promise<MachinePeer[]> {
  return parseMachinePeers(await machineRequest(server, '/api/peers', signal));
}

/** Grava em `server` o endereço e a senha da máquina `id`. `auto`: ninguém pediu, e quem a pessoa tirou de lá é recusada
 *  (`peers_removed`). */
export async function registerPeer(server: Server, id: string, url: string, token: string, signal: AbortSignal, auto = false): Promise<MachinePeer[]> {
  if (!id || !validMachineIdentifier(id)) throw new Error(m.mobile_machines_identifier_hint());
  const base_url = checkedMachineUrl(url);
  if (isLocalMachineUrl(base_url)) throw new Error(m.mobile_machines_no_reachable_address());
  if (!token.trim()) throw new Error(m.mobile_machines_token_required());
  return parseMachinePeers(await machineRequest(server, '/api/peers', signal, 'POST', { id, base_url, token, ...(auto ? { auto } : {}) }));
}

export async function readReach(server: Server, signal: AbortSignal): Promise<MachineReach> {
  const value = await machineRequest(server, '/api/alcance', signal, 'GET', undefined, 30_000);
  if (!object(value) || typeof value.loopback !== 'boolean' || typeof value.bind !== 'string' || !Array.isArray(value.enderecos)
    || !value.enderecos.every((a) => object(a) && ['nesta_maquina', 'rede_local', 'tailscale', 'publico'].includes(String(a.tipo))
      && typeof a.url === 'string' && typeof a.estado === 'string' && typeof a.motivo === 'string' && duration(a.tempo_ms))) throw invalid();
  return value as MachineReach;
}

/** O endereço por onde as outras máquinas chegam a `server`: o salvo, ou um que ele mediu quando o salvo é só dele. */
export async function ownerAddress(server: Server, signal: AbortSignal): Promise<string> {
  const base = checkedMachineUrl(server.baseUrl);
  if (!isLocalMachineUrl(base)) return base;
  const reach = await readReach(server, signal);
  const port = new URL(base).port;
  const address = reach.enderecos.filter((a) => {
    if (a.estado !== 'ok' || a.tipo === 'nesta_maquina' || !a.url) return false;
    try { const url = checkedMachineUrl(a.url); return !isLocalMachineUrl(url) && (!new URL(url).port || new URL(url).port === port); }
    catch { return false; }
  }).sort((a, b) => (a.tempo_ms ?? Infinity) - (b.tempo_ms ?? Infinity))[0];
  if (!address) throw new Error(m.mobile_machines_no_reachable_address());
  return checkedMachineUrl(address.url);
}

/** A senha do dono, se este aparelho a tem. Token de aparelho é deste aparelho: gravado no `peers.json` de outra máquina, viraria credencial dela.
 *  A máquina importada chega sem `credential`; no endereço do Connect o token dela só pode ser o de um aparelho. */
export function peerSecret(server: Server): string | undefined {
  if (server.credential === 'device') return server.ownerToken;
  return new URL(server.baseUrl).hostname.replace(/\.$/, '').endsWith('.hangar.dev.br') ? undefined : server.token;
}
