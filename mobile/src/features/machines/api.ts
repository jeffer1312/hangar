import {
  checkedMachineUrl as normalizeUrl, comTeto, ensureActive, getConfigForServer, isNoResponse, machineRequest as request, ownerAddress, parseMachinePeers as peers,
  peerSecret, readMachinePeers as readPeers, readReach, registerPeer, tailscaleHost, validMachineIdentifier as validIdentifier, verifyServerIdentity, type LanInfo, type MachinePeer as Peer, type MachineReach as Reach, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

export { ensureActive, normalizeUrl, ownerAddress, readPeers, readReach, registerPeer, validIdentifier, type Peer, type Reach };

export type MachineId = { identificador: string; lan_url: string };
export type Warning = { id: string; estado: string; motivo: string };
export type Check = { estado: 'ok' | 'estranho' | 'falhou' | 'recusou' | 'nao_configurado'; identificador: string; motivo: string; tempo_ms: number | null };
export type Discovered = { nome: string; base_url: string; hosts?: string[]; connect_error?: string };
const object = (value: unknown): value is Record<string, unknown> => !!value && typeof value === 'object' && !Array.isArray(value);
const duration = (value: unknown) => value === null || (typeof value === 'number' && Number.isFinite(value) && value >= 0);
const invalid = () => new Error(m.mobile_machines_invalid_response());
export const reason = (error: unknown) => error instanceof Error
  ? error.message === 'machine_address_duplicate' ? m.mobile_machines_duplicate_address() : error.message
  : m.erro_desconhecido();
export function tailscaleFailure(error: unknown, baseUrl: string): string | null {
  const host = isNoResponse(error) ? tailscaleHost(baseUrl) : null;
  if (!host) return null;
  const hint = m.login_tailscale_sem_acesso({ host });
  return error instanceof Error && error.message ? `${hint}\n\n${error.message}` : hint;
}

export async function readIdentifier(server: Server, signal: AbortSignal): Promise<MachineId> {
  const value = await request(server, '/api/peers/identificador', signal);
  if (!object(value) || typeof value.identificador !== 'string' || !validIdentifier(value.identificador) || typeof value.lan_url !== 'string') throw invalid();
  return { identificador: value.identificador, lan_url: value.lan_url };
}

export async function confirmMachineRoute(server: Server, address: string, signal: AbortSignal): Promise<LanInfo> {
  const url = normalizeUrl(address);
  const id = server.lan?.id || server.remote?.id || (await readIdentifier(server, signal)).identificador;
  ensureActive(signal);
  if (!id) throw new Error(m.mobile_machines_known_identifier_required());
  const target = { url, id };
  if (!await verifyServerIdentity(server, target, comTeto(signal, 15_000))) throw new Error(m.mobile_machines_identity_unconfirmed());
  ensureActive(signal);
  // A sonda usa uma chave própria para atingir o endereço escolhido, sem reutilizar a rota antiga.
  const candidate = { id: `machine-probe:${url}`, label: server.label, baseUrl: url, token: server.token };
  const config = await getConfigForServer(candidate, 15_000);
  ensureActive(signal);
  if (!config || !config.campos || typeof config.campos !== 'object') throw invalid();
  return target;
}

export async function saveIdentifier(server: Server, identificador: string, signal: AbortSignal): Promise<{ identificador: string; avisos: Warning[] }> {
  if (!validIdentifier(identificador)) throw new Error(m.mobile_machines_identifier_hint());
  const value = await request(server, '/api/peers/identificador', signal, 'PUT', { identificador });
  if (!object(value) || typeof value.identificador !== 'string' || !validIdentifier(value.identificador) || !Array.isArray(value.avisos)
    || !value.avisos.every((w) => object(w) && typeof w.id === 'string' && typeof w.estado === 'string' && typeof w.motivo === 'string')) throw invalid();
  return value as { identificador: string; avisos: Warning[] };
}

export type DevMode = { developer: boolean; channel: string; checkout: string };

/** O modo da máquina migrada, do `GET /api/atualizacao`. `null`: servidor sem a troca pela tela ou máquina sem migrar. */
export async function readDevMode(server: Server, signal: AbortSignal): Promise<DevMode | null> {
  let value: unknown;
  try { value = await request(server, '/api/atualizacao', signal, 'GET', undefined, 20_000); }
  catch (error) {
    if ([404, 405].includes((error as { status?: number }).status ?? 0)) return null;
    throw error;
  }
  if (!object(value)) throw invalid();
  if ((value.modo !== 'pacote' && value.modo !== 'desenvolvedor') || typeof value.canal !== 'string') return null;
  return { developer: value.modo === 'desenvolvedor', channel: value.canal, checkout: typeof value.checkout === 'string' ? value.checkout : '' };
}

/** `POST /api/atualizacao/dev-mode`: o pid do executor a acompanhar, ou o `detalhe` quando a máquina já estava no modo pedido. */
export async function switchDevMode(server: Server, on: boolean, checkout: string, signal: AbortSignal): Promise<{ pid: number } | { already: string }> {
  // O teto do nativo: a rota confere o checkout antes de lançar o executor.
  const value = await request(server, '/api/atualizacao/dev-mode', signal, 'POST', on ? { on, checkout } : { on }, 30_000);
  if (object(value) && value.nada_a_fazer === true) return { already: typeof value.detalhe === 'string' ? value.detalhe : '' };
  if (!object(value) || value.ok !== true || typeof value.pid !== 'number' || !Number.isSafeInteger(value.pid) || value.pid <= 0) throw invalid();
  return { pid: value.pid };
}

/** A regra do `install_id` no servidor (`redeem_from` em `hangar-connect`). */
export const validInstallField = (value: string) => /^[A-Za-z0-9_-]{1,64}$/.test(value);

/** Aparelho no `devices.json` da máquina. `account_device`: liberado pela conta do Connect (servidor antigo não manda).
 *  `peer`: o computador a quem esta máquina deu a chave ao adicioná-lo; sem ele, é um app. */
export type LocalDevice = { device_id: string; name: string; status: 'pending' | 'approved' | 'denied'; created_at?: number;
  last_seen?: number | null; install_code?: string; account_device?: string; peer?: string | null };
const optionalNumber = (value: unknown) => value === undefined || value === null || (typeof value === 'number' && Number.isFinite(value));
export async function readDevices(s: Server, signal: AbortSignal): Promise<LocalDevice[]> {
  const value = await request(s, '/api/connect/devices', signal);
  if (!Array.isArray(value) || !value.every((d) => object(d) && typeof d.device_id === 'string' && typeof d.name === 'string'
    && ['pending', 'approved', 'denied'].includes(String(d.status)) && optionalNumber(d.created_at) && optionalNumber(d.last_seen)
    && (d.install_code === undefined || typeof d.install_code === 'string')
    && (d.account_device === undefined || d.account_device === null || typeof d.account_device === 'string')
    && (d.peer === undefined || d.peer === null || typeof d.peer === 'string'))) throw invalid();
  return value as LocalDevice[];
}
export async function approveDevice(s: Server, id: string, signal: AbortSignal): Promise<void> {
  await request(s, `/api/connect/devices/${encodeURIComponent(id)}/approve`, signal, 'POST');
}
/** Recusa quem espera aprovação e revoga quem já entrou, com tudo o que ele aprovou. */
export async function removeDevice(s: Server, id: string, signal: AbortSignal): Promise<void> {
  await request(s, `/api/connect/devices/${encodeURIComponent(id)}`, signal, 'DELETE');
}
/** Migração: a máquina onde este aparelho já foi aprovado prova o segredo dele ao serviço e o libera na conta. */
export async function vouchAccountDevice(s: Server, deviceId: string, deviceSecret: string, signal: AbortSignal): Promise<void> {
  await request(s, '/api/connect/account-devices/self', signal, 'POST', { device_id: deviceId, device_secret: deviceSecret });
}
export async function enablePeer(s: Server, id: string, enabled: boolean, signal: AbortSignal): Promise<Peer[]> {
  return peers(await request(s, `/api/peers/${encodeURIComponent(id)}/enabled`, signal, 'PUT', { enabled }));
}
export async function removePeer(s: Server, id: string, signal: AbortSignal): Promise<Peer[]> {
  return peers(await request(s, `/api/peers/${encodeURIComponent(id)}`, signal, 'DELETE'));
}
export async function checkPeer(s: Server, url: string, id: string, signal: AbortSignal): Promise<Check> {
  const value = await request(s, `/api/peers/check?url=${encodeURIComponent(normalizeUrl(url))}&id=${encodeURIComponent(id)}`, signal, 'GET', undefined, 30_000);
  if (!object(value) || !['ok', 'estranho', 'falhou', 'recusou', 'nao_configurado'].includes(String(value.estado))
    || typeof value.identificador !== 'string' || typeof value.motivo !== 'string' || !duration(value.tempo_ms)) throw invalid();
  const check = value as Check;
  return check.estado === 'ok' && check.identificador !== id
    ? { ...check, estado: 'estranho', motivo: check.motivo || `${id} ≠ ${check.identificador}` } : check;
}
export async function discover(s: Server, signal: AbortSignal): Promise<Discovered[]> {
  const value = await request(s, '/api/peers/descobrir', signal, 'GET', undefined, 30_000);
  if (!Array.isArray(value) || !value.every((d) => object(d) && typeof d.nome === 'string' && typeof d.base_url === 'string'
    && (d.hosts === undefined || Array.isArray(d.hosts) && d.hosts.every((host: unknown) => typeof host === 'string')))) throw invalid();
  return value.map((d) => {
    const failure = object(d.connect_error) && typeof d.connect_error.msg === 'string' ? d.connect_error.msg : undefined;
    return { nome: d.nome, base_url: normalizeUrl(d.base_url), ...(d.hosts ? { hosts: d.hosts } : {}), ...(failure ? { connect_error: failure } : {}) };
  });
}
export async function registerBoth(owner: Server, remote: Server, remoteId: string, signal: AbortSignal): Promise<{ directions: Directions; partial: string }> {
  const identity = await readIdentifier(owner, signal);
  if (!identity.identificador || !remoteId) throw new Error(m.mobile_machines_identifier_required());
  if (identity.identificador === remoteId) throw new Error(m.mobile_machines_identifier_distinct());
  const confirmed = await readIdentifier(remote, signal);
  if (confirmed.identificador !== remoteId) {
    throw new Error(m.mobile_machines_other_machine({ expected: remoteId, actual: confirmed.identificador || '—' }));
  }
  const url = await ownerAddress(owner, signal);
  const remoteSecret = peerSecret(remote);
  const ownerSecret = peerSecret(owner);
  if (remoteSecret) await registerPeer(owner, remoteId, remote.baseUrl, remoteSecret, signal);
  let partial = remoteSecret && ownerSecret ? '' : m.mobile_machines_peer_no_owner_password();
  if (ownerSecret) {
    try { await registerPeer(remote, identity.identificador, url, ownerSecret, signal); }
    catch (error) { ensureActive(signal); partial = reason(error); }
  }
  const directions = await measureDirections(owner, { id: remoteId, base_url: remote.baseUrl }, remote, signal, { id: identity.identificador, url });
  if (!partial && (directions.forward?.estado !== 'ok' || directions.back?.estado !== 'ok')) {
    partial = directions.forwardError || directions.backError || [directions.forward?.estado, directions.back?.estado].filter(Boolean).join(' · ');
  }
  return { directions, partial };
}

export type Directions = { forward?: Check; back?: Check; forwardError?: string; backError?: string };
export async function measureDirections(owner: Server, peer: Pick<Peer, 'id' | 'base_url'>, remote: Server | null, signal: AbortSignal, ownerTarget?: { id: string; url: string }): Promise<Directions> {
  const [forward, back] = await Promise.allSettled([
    checkPeer(owner, peer.base_url, peer.id, signal),
    (async () => {
      if (!remote) return undefined;
      const target = ownerTarget ?? await (async () => {
        const identity = await readIdentifier(owner, signal);
        if (!identity.identificador) throw new Error(m.mobile_machines_identifier_required());
        return { id: identity.identificador, url: await ownerAddress(owner, signal) };
      })();
      return checkPeer(remote, target.url, target.id, signal);
    })(),
  ]);
  ensureActive(signal);
  return {
    ...(forward.status === 'fulfilled' ? { forward: forward.value } : { forwardError: reason(forward.reason) }),
    ...(back.status === 'fulfilled' && back.value ? { back: back.value } : { backError: back.status === 'rejected' ? reason(back.reason) : m.mobile_machines_back_unchecked() }),
  };
}
