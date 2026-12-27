// Rota até cada servidor: o endereço da rede local quando ele responde como a MESMA máquina, senão
// o Connect, senão o `baseUrl` (Tailscale). `baseUrl` continua sendo a identidade da entrada; só a rede muda.
import { apiEnv } from './apiEnv';
import { errorClass, registrar as registrarDiag } from './diag';
import { hmacSha256Hex, sha256Hex } from './hmac';
import type { LanInfo, Server } from './servers';
import { ipPrivado, tailscaleHost } from './share';

// Rede local responde em poucos ms; fora dela o IP não existe ou é outra máquina.
const PRAZO_LAN_MS = 800;
export const PRAZO_PRINCIPAL_MS = 4000;
// Quanto o Connect mudo ainda segura a decisão depois de outra rota responder.
const CONNECT_GRACE_MS = 1500;
// Com Connect, o endereço salvo de fora da rede local só começa depois disso sem resposta do Connect.
const CONNECT_HEAD_START_MS = 2000;
// Na volta do segundo plano a rede do aparelho ainda acorda: a prova do Connect sem resposta vale uma
// segunda tentativa, logo depois.
const CONNECT_RETRY_MS = 1000;
// Teto de quem espera a decisão sem confiar no abort do fetch; com Connect, cabem a segunda prova e a leitura da
// rede local pelo próprio Connect.
const ROUTE_WAIT_MS = 6000;
// Aparelho sem Tailscale nunca acha a rota: cada "não achei" seguido da mesma máquina espera mais.
const REMOTE_RETRY_MS = [30_000, 60_000, 120_000, 300_000, 600_000, 1_800_000];

const rotas = new Map<string, { base: string; connection: string }>();
const emCurso = new Map<string, { promise: Promise<void>; connection: string }>();
const generations = new Map<string, object>();
const remoteReads = new Map<string, { promise: Promise<LanInfo | null>; expires: number; misses: number }>();
const reachReads = new Map<string, { promise: Promise<unknown>; expires: number }>();
const routeListeners = new Set<() => void>();
const connectionKey = (server: Server) => JSON.stringify([server.baseUrl, server.token]);
const keyServerId = (key: string) => (JSON.parse(key) as unknown[])[0];

/** Avisa quando a rota de algum servidor muda: URL de mídia montada antes ficaria no endereço velho. */
export function subscribeRoutes(listener: () => void): () => void {
  routeListeners.add(listener);
  return () => { routeListeners.delete(listener); };
}

// Um ouvinte que lança não pode parar os outros nem a troca de rota, que nunca rejeita.
function notifyRoutes(): void {
  for (const listener of [...routeListeners]) {
    try { listener(); }
    catch (error) {
      registrarDiag({ evento: 'rota.ouvinte_falhou', nivel: 'aviso', codigo: error instanceof Error ? error.name : 'erro' });
    }
  }
}

function setRoute(id: string, route: { base: string; connection: string }): void {
  const before = rotas.get(id);
  rotas.set(id, route);
  if (!before || before.base !== route.base || before.connection !== route.connection) notifyRoutes();
}
const isLoopbackUrl = (url: string) => /^https?:\/\/(127\.0\.0\.1|localhost|\[::1\])(:|\/|$)/.test(url);

// Servidor que saiu da lista: endereço que nunca resolve (RFC 2606). Vazio iria à origem da
// página, que leva o cookie de login dela; a rota local guardada iria à máquina antiga.
export const REMOVED_BASE = 'http://servidor-removido.invalid';
export const UNCONFIRMED_BASE = 'http://server-unconfirmed.invalid';

function requiresRouteProof(s: Server): boolean {
  return !!(s.lan?.id || s.remote?.id) && s.baseUrl.startsWith('http:')
    && !s.invite && !isLoopbackUrl(s.baseUrl);
}

export function baseOf(s: Server): string {
  if (s.removed) return REMOVED_BASE;
  const route = rotas.get(s.id);
  if (route?.connection === connectionKey(s)) return route.base;
  return requiresRouteProof(s) ? UNCONFIRMED_BASE : s.baseUrl;
}

export type RouteKind = 'local' | 'tailscale' | 'saved' | 'connect';

const trimSlash = (url: string) => url.replace(/\/+$/, '');

/** Caminho em uso, para a tela dizer por onde o app chega à máquina. */
export function routeKind(s: Server): RouteKind {
  const base = trimSlash(baseOf(s));
  const isBase = (url?: string) => !!url && trimSlash(url) === base;
  if (isBase(s.lan?.url)) return 'local';
  if (isBase(s.remote?.url)) return 'tailscale';
  if (isBase(s.connect?.url)) return 'connect';
  return tailscaleHost(s.baseUrl) !== null ? 'tailscale' : 'saved';
}

/** O caminho em uso nos nomes de `rota.escolhida`, para o diário; sem rota provada, nenhum. */
export function routeLabel(s: Server): 'principal' | 'rede_local' | 'tailscale' | 'connect' | undefined {
  const base = baseOf(s);
  if (base === UNCONFIRMED_BASE || base === REMOVED_BASE) return undefined;
  const isBase = (url?: string) => !!url && trimSlash(url) === trimSlash(base);
  if (isBase(s.baseUrl)) return 'principal';
  if (isBase(s.lan?.url)) return 'rede_local';
  if (isBase(s.remote?.url)) return 'tailscale';
  if (isBase(s.connect?.url)) return 'connect';
  return undefined;
}

export function rotaDecidida(id: string, server?: Server): boolean {
  const route = rotas.get(id);
  return !!route && (!server || route.connection === connectionKey(server));
}

/** Falha de conexão: a rede pode ter mudado, a próxima conexão decide de novo. */
export function esquecerRota(id: string): void {
  const had = rotas.delete(id);
  emCurso.delete(id);
  generations.delete(id);
  // Conexão nova pode ser outra rede: a sonda volta ao primeiro intervalo, sem repetir a cada queda.
  for (const [key, read] of remoteReads) if (keyServerId(key) === id) {
    read.misses = 0;
    read.expires = Math.min(read.expires, Date.now() + REMOTE_RETRY_MS[0]);
  }
  if (had) notifyRoutes();
}

// A resposta testa todos os endereços da máquina: quem pergunta junto divide a mesma leitura.
function readReach(server: Server, base: string): Promise<unknown> {
  const key = JSON.stringify([server.id, base, server.token]);
  const existing = reachReads.get(key);
  if (existing && existing.expires > Date.now()) return existing.promise;
  for (const [old, read] of reachReads) if (read.expires <= Date.now()) reachReads.delete(old);
  const promise = (async () => {
    const response = await fetch(`${base}/api/alcance`, {
      headers: { Authorization: `Bearer ${server.token}` }, signal: AbortSignal.timeout(8000), redirect: 'error',
    });
    if (!response.ok) throw Object.assign(new Error(`remote_discovery_http_${response.status}`), { status: response.status });
    return await response.json() as unknown;
  })();
  const entry = { promise, expires: Date.now() + 30_000 };
  reachReads.set(key, entry);
  // Falha não fica no cache: a rede que voltou é lida na hora.
  promise.catch(() => { if (reachReads.get(key) === entry) reachReads.delete(key); });
  return promise;
}

/** A máquina avisou que o Connect mudou: a próxima leitura de `/api/alcance` vai à rede, sem a guardada. */
export function forgetReach(id: string): void {
  for (const key of reachReads.keys()) if (keyServerId(key) === id) reachReads.delete(key);
}

/** Descobre uma alternativa remota depois de uma conexão autenticada. */
export function discoverRemoteRoute(server: Server): Promise<LanInfo | null> {
  if (server.invite || server.removed || server.ephemeral || !server.lan?.id) return Promise.resolve(null);
  if (server.remote?.id === server.lan.id) return Promise.resolve(server.remote);
  const key = JSON.stringify([server.id, server.baseUrl, server.token, server.lan.id]);
  const existing = remoteReads.get(key);
  if (existing && existing.expires > Date.now()) return existing.promise;
  const read = (async () => {
    const base = baseOf(server);
    if (base === UNCONFIRMED_BASE) return null;
    const value = await readReach(server, base);
    const addresses = (value as { enderecos?: unknown } | null)?.enderecos;
    if (!Array.isArray(addresses)) throw new Error('remote_discovery_invalid_response');
    for (const item of addresses) {
      if (item?.tipo !== 'tailscale' || typeof item.url !== 'string' || !item.url) continue;
      const url = new URL(item.url);
      if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password || url.search || url.hash) continue;
      const target = { url: url.toString().replace(/\/+$/, ''), id: server.lan!.id };
      if (await verifyServerIdentity(server, target, AbortSignal.timeout(PRAZO_PRINCIPAL_MS))) return target;
    }
    return null;
  })().catch((error: unknown) => {
    registrarDiag({ evento: 'rota.descoberta_falhou', nivel: 'aviso', codigo: error instanceof Error ? error.name : 'erro', classe: errorClass(error) }, server.baseUrl);
    return null;
  }).then((result) => {
    const current = remoteReads.get(key);
    if (current?.promise === read) {
      current.expires = result ? Infinity : Date.now() + REMOTE_RETRY_MS[Math.min(current.misses++, REMOTE_RETRY_MS.length - 1)];
    }
    return result;
  });
  remoteReads.set(key, { promise: read, expires: Infinity, misses: existing?.misses ?? 0 });
  return read;
}

/** Endereço que a máquina anuncia para o Connect; `null` sem Connect, em máquina antiga ou em falha. */
export async function readConnectUrl(server: Server): Promise<string | null> {
  const base = baseOf(server);
  if (base === UNCONFIRMED_BASE || base === REMOVED_BASE) return null;
  try {
    const raw = ((await readReach(server, base)) as { connect?: unknown } | null)?.connect;
    if (typeof raw !== 'string' || !raw) return null;
    const url = new URL(raw);
    if (url.protocol !== 'https:' || url.username || url.password || url.search || url.hash) return null;
    return url.toString().replace(/\/+$/, '');
  } catch (error) {
    registrarDiag({ evento: 'connect.leitura_falhou', nivel: 'aviso', codigo: error instanceof Error ? error.name : 'erro', classe: errorClass(error) }, server.baseUrl);
    return null;
  }
}

// Só com credencial de aparelho: pelo Connect a senha do dono volta 401, e 401 tira o servidor da lista.
export async function discoverConnectRoute(server: Server): Promise<LanInfo | null> {
  const id = server.lan?.id;
  if (server.credential !== 'device' || !server.deviceId || server.invite || !id) return null;
  const url = await readConnectUrl(server);
  if (!url) return null;
  if (server.connect?.url === url && server.connect.id === id) return server.connect;
  const target = { url, id };
  return await verifyServerIdentity(server, target, AbortSignal.timeout(PRAZO_PRINCIPAL_MS)) ? target : null;
}

// IP privado ou de enlace: o endereço salvo na rede local não espera o Connect.
function isPrivateNetworkUrl(url: string): boolean {
  let host: string;
  try { host = new URL(url).hostname.toLowerCase().replace(/^\[|\]$/g, ''); } catch { return false; }
  if (/^\d+\.\d+\.\d+\.\d+$/.test(host)) return ipPrivado(host) || host.startsWith('169.254.');
  return /^(f[cd][0-9a-f]{2}|fe[89ab][0-9a-f]):/.test(host);
}

function connectCandidate(s: Server): LanInfo | null {
  return s.credential === 'device' && s.deviceId && s.connect?.url && s.connect.url !== s.baseUrl ? s.connect : null;
}

async function perguntar(base: string, token: string, ms: number): Promise<{ identificador?: string; lan_url?: string } | null> {
  try {
    const r = await fetch(`${base}/api/peers/identificador`, {
      headers: { Authorization: `Bearer ${token}` }, signal: AbortSignal.timeout(ms),
    });
    return r.ok ? (await r.json()) as { identificador?: string; lan_url?: string } : null;
  } catch {
    return null;
  }
}

// Página HTTPS não pode chamar http:// (o navegador bloqueia): nem tenta.
function lanPermitida(url: string): boolean {
  return !(apiEnv().origin?.startsWith('https:') && url.startsWith('http:'));
}

// `newest`: nenhuma leitura que começou depois desta já respondeu; só assim a resposta grava.
async function aprender(s: Server, current: () => boolean, newest: () => boolean, base = s.baseUrl, timeout = PRAZO_PRINCIPAL_MS): Promise<LanInfo | null> {
  const r = await perguntar(base, s.token, timeout);
  if (!r?.identificador || !current()) return null;
  const lan = { url: (r.lan_url ?? '').replace(/\/+$/, ''), id: r.identificador };
  if (newest() && (lan.url !== s.lan?.url || lan.id !== s.lan?.id)) apiEnv().rememberLan?.(s.id, lan, s);
  return lan;
}

function desafio(): string {
  const b = new Uint8Array(16);
  if (globalThis.crypto?.getRandomValues) globalThis.crypto.getRandomValues(b);
  else for (let i = 0; i < b.length; i++) b[i] = Math.floor(Math.random() * 256);
  return Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
}

/** Quanto esperar a decisão de rota de `s` antes de seguir sem ela (o fetch pode ignorar o abort). */
export function routeWaitMs(s: Server): number {
  return ROUTE_WAIT_MS + (connectCandidate(s) ? CONNECT_RETRY_MS + PRAZO_PRINCIPAL_MS + CONNECT_GRACE_MS : 0);
}

// Mesmo IP em outra rede pode ser outra máquina: o token só vai ao destino depois de ele
// provar que conhece o token (HMAC do desafio) e dizer o mesmo nome.
export async function verifyServerIdentity(s: Server, target: LanInfo | null | undefined, signal?: AbortSignal): Promise<boolean> {
  return await proveIdentity(s, target, signal) === 'proven';
}

// `unreachable`: nenhuma resposta (rede ou prazo), o único caso que vale tentar de novo.
async function proveIdentity(s: Server, target: LanInfo | null | undefined, signal?: AbortSignal): Promise<'proven' | 'refused' | 'unreachable'> {
  if (!target?.url || !target.id || !lanPermitida(target.url)) return 'refused';
  const d = desafio();
  // A máquina guarda só o hash do token do aparelho, e ele é a chave da prova.
  const device = s.credential === 'device' ? s.deviceId : undefined;
  const key = device ? sha256Hex(new TextEncoder().encode(s.token)) : s.token;
  const query = device ? `&device=${encodeURIComponent(device)}` : '';
  let r: { identificador?: string; prova?: string } | null = null;
  let bound = '';
  try {
    // A prova de aparelho é pública: sem o host, uma rede hostil a repassaria do endereço do Connect.
    if (device) bound = `|${new URL(target.url).host}`;
  } catch {
    return 'refused';
  }
  try {
    const res = await fetch(`${target.url}/api/peers/prova?desafio=${d}${query}`, {
      signal: signal ?? AbortSignal.timeout(PRAZO_LAN_MS), credentials: 'omit',
    });
    r = res.ok ? (await res.json()) as { identificador?: string; prova?: string } : null;
  } catch (error) {
    return error instanceof SyntaxError ? 'refused' : 'unreachable';
  }
  return r?.identificador === target.id && r.prova === hmacSha256Hex(key, `${d}|${target.id}${bound}`) ? 'proven' : 'refused';
}

// Com Connect: rede local provada, Connect provado, o resto; o endereço salvo de fora da rede local só
// é tentado quando o Connect falha ou demora. Sem ele, o endereço local ganha só se provar a identidade
// ANTES de o principal responder: o mesmo IP alcançado por VPN de outra rede responde, mas mais devagar
// que o Tailscale.
async function decidir(s: Server, current: () => boolean): Promise<void> {
  const anterior = baseOf(s);
  const inicio = Date.now();
  let primaryAnswered = false;
  let discovered = null as string | null;
  let primaryConfirmed = !requiresRouteProof(s);
  let settled = false;
  const connect = connectCandidate(s);
  const savedWaits = !!connect && !isPrivateNetworkUrl(s.baseUrl);
  let openSaved: (go: boolean) => void = () => {};
  const savedTurn = savedWaits ? new Promise<boolean>((resolve) => {
    const timer = setTimeout(() => openSaved(true), CONNECT_HEAD_START_MS);
    openSaved = (go) => { clearTimeout(timer); resolve(go); };
  }) : null;
  const waitSavedTurn = async (turn: Promise<boolean>) => {
    if (!await turn || settled || !current()) throw new Error('saved_not_needed');
  };
  // A máquina pode trocar de rede no meio da decisão: a resposta atrasada de uma leitura mais velha não apaga a nova.
  let reads = 0;
  let newestAnswered = 0;
  const inspect = async (base: string, timeout: number) => {
    const started = Date.now();
    const order = ++reads;
    const learned = await aprender(s, current, () => {
      if (order < newestAnswered) return false;
      newestAnswered = order;
      return true;
    }, base, timeout);
    const elapsed = Date.now() - started;
    if (!learned) throw new Error('primary_unavailable');
    if (base === s.baseUrl) primaryAnswered = true;
    if (learned.url && learned.url !== s.lan?.url) {
      const probeStarted = Date.now();
      if (await verifyServerIdentity(s, learned) && (connect || Date.now() - probeStarted <= elapsed)) return discovered = learned.url;
    }
    return base;
  };
  const principal = (async () => {
    if (savedTurn) await waitSavedTurn(savedTurn);
    const started = Date.now();
    const id = s.lan?.id || s.remote?.id;
    if (id && requiresRouteProof(s)) {
      if (!await verifyServerIdentity(s, { url: s.baseUrl, id }, AbortSignal.timeout(PRAZO_PRINCIPAL_MS))) {
        throw new Error('primary_unconfirmed');
      }
      primaryAnswered = true;
    }
    primaryConfirmed = true;
    const remaining = PRAZO_PRINCIPAL_MS - (Date.now() - started);
    return remaining > 0 ? inspect(s.baseUrl, remaining) : s.baseUrl;
  })();
  const lanProof = s.lan?.url && (connect || s.lan.url !== s.baseUrl) ? verifyServerIdentity(s, s.lan) : Promise.resolve(false);
  const prove = async (route: LanInfo, proof: Promise<boolean>) => {
    if (!await proof) throw new Error('route_unconfirmed');
    return primaryAnswered ? s.baseUrl : route.url;
  };
  const candidates = [principal];
  if (s.lan?.url && s.lan.url !== s.baseUrl) candidates.push(prove(s.lan, lanProof));
  if (s.remote?.url && s.remote.url !== s.baseUrl) candidates.push((async () => {
    if (savedTurn) await waitSavedTurn(savedTurn);
    const started = Date.now();
    const base = await prove(s.remote!, verifyServerIdentity(s, s.remote, AbortSignal.timeout(PRAZO_PRINCIPAL_MS)));
    const remaining = PRAZO_PRINCIPAL_MS - (Date.now() - started);
    if (remaining <= 0 || !current()) return base;
    return inspect(base, remaining).catch(() => base);
  })());
  const others = new Promise<string | null>((resolve) => {
    let remaining = candidates.length;
    for (const candidate of candidates) void candidate.then(resolve, () => {
      if (--remaining === 0) resolve(null);
    });
  });
  let preferred: string | null = null;
  if (connect) {
    const connectProof = (async () => {
      const first = await proveIdentity(s, connect, AbortSignal.timeout(PRAZO_PRINCIPAL_MS));
      // Falhou: o salvo começa já; provado: o salvo nem começa.
      openSaved(first !== 'proven');
      if (first !== 'unreachable') return first === 'proven';
      await new Promise((resolve) => setTimeout(resolve, CONNECT_RETRY_MS));
      // Decisão já tomada por outra rota (ou trocada): a segunda prova não mudaria nada.
      if (settled || !current()) return false;
      return await verifyServerIdentity(s, connect, AbortSignal.timeout(PRAZO_PRINCIPAL_MS));
    })();
    const giveUp = others.then((route) => new Promise<boolean>((resolve) => {
      if (route) setTimeout(() => resolve(false), CONNECT_GRACE_MS);
    }));
    if (await lanProof) preferred = s.lan!.url;
    else {
      const connected = await Promise.race([connectProof, giveUp]);
      // Provado, o Connect responde o identificador no lugar do salvo e ensina a rede local nova.
      const viaConnect = connected && !discovered ? await inspect(connect.url, CONNECT_GRACE_MS).catch(() => connect.url) : null;
      // Lido depois da espera: a rede local que o salvo provou nesse meio-tempo ainda vence o Connect.
      preferred = discovered ?? viaConnect;
    }
  }
  const chosen = preferred ?? await others ?? (primaryConfirmed ? s.baseUrl : UNCONFIRMED_BASE);
  settled = true;
  openSaved(false);
  if (!current()) return;
  setRoute(s.id, { base: chosen, connection: connectionKey(s) });
  if (chosen !== anterior) {
    const detalhe = chosen === s.baseUrl ? 'principal' : chosen === s.remote?.url ? 'tailscale' : chosen === connect?.url ? 'connect' : 'rede_local';
    registrarDiag({ evento: 'rota.escolhida', detalhe, ms: Date.now() - inicio }, s.baseUrl);
  }
}

/** Decide a rota de um servidor. Nunca rejeita; chamadas simultâneas dividem a mesma decisão. */
export function decidirRota(s: Server): Promise<void> {
  // Mesma origem ou esta própria máquina já é o caminho mais curto.
  if (s.invite || !s.baseUrl || isLoopbackUrl(s.baseUrl)) {
    setRoute(s.id, { base: s.baseUrl, connection: connectionKey(s) });
    return Promise.resolve();
  }
  const connection = connectionKey(s);
  const existing = emCurso.get(s.id);
  if (existing?.connection === connection) return existing.promise;
  const generation = {};
  generations.set(s.id, generation);
  const current = () => generations.get(s.id) === generation;
  const promise = decidir(s, current).catch((e: unknown) => {
      if (!current()) return;
      setRoute(s.id, { base: requiresRouteProof(s) ? UNCONFIRMED_BASE : s.baseUrl, connection });
      registrarDiag({ evento: 'rota.falhou', nivel: 'erro', codigo: e instanceof Error ? e.name : 'erro', classe: errorClass(e) }, s.baseUrl);
    }).finally(() => { if (current()) emCurso.delete(s.id); });
  emCurso.set(s.id, { promise, connection });
  return promise;
}

export function _resetRotasForTests(): void {
  rotas.clear();
  emCurso.clear();
  remoteReads.clear();
  reachReads.clear();
  generations.clear();
}
