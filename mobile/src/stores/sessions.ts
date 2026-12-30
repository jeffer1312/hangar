import { create } from 'zustand';
import { errorClass, listMachines, openMachineEvents, parseMachineOnline, openSessionsStream, deviceIdentityReady, aggregateSessions, parseWhatsAppOutboxEvent, jsonlDaSessao, sweepHidden, registrarDiag, decidirRota, routeLabel, routeWaitMs, discoverConnectRoute, discoverRemoteRoute, upgradeToDevice, esquecerRota, forgetReach, routeKind, parseConnectEvent, rotaDecidida, baseOf, UNCONFIRMED_BASE, probeServerResponse, comTeto, parseTagsEvent, parseWorkReviewsEvent, parseBenchEvent, parseHideChildren, parseIntegrationApprovalEvent, parseLoginExpiringEvent, patchSlot, applyListFrame, placeExternalRows, listExternalPairs, attachGuest, createExternalPairSync, knownMachineId } from '@hangar/core';
import type { AccountSession, EventSourceLike, HideChildrenChoice, SessionInfo, Server, AggSession, ExternalPair, TagsEvent, VaultEvent, VaultRequest, IntegrationApprovalEvent, WhatsAppOutboxEvent, LoginExpiringEvent } from '@hangar/core';
import { RETRY_DELAYS_MS, definirArmazem, definirProtegido, definirSemPrazo, isServerParked, parkServer, registrarFalha, registrarSucesso, retryAfterMs, estaDesligado, startOutage, endOutage, respondeuRecentemente, retentarAgora, esquecerServidor, onServerRecovered, _limparEsfriamentoParaTestes } from '@hangar/core';
import type { ListSnapshot, Slot, ServerBucket, Aggregate } from '@hangar/core';
import { serverIdents } from './serverIdents';
import { useServers } from './servers';
import { checkPeer } from '../features/machines/api';
import { parseNoticeIgnores } from '../features/notices/notices';
import { clearWorkReviewSummaries, setWorkReviewSummaries } from '../features/workReview/summaries';
import { clearBenchFeed, dropBenchFeed, setBenchFeed, staleBenchFeed } from '../features/bench/benchFeed';
import { clearKeptRowSummaries, trackSessionSummaries } from '../features/sessions/keptSummary';
import { applyAssistantEvent } from '../features/assistant/model';
import * as m from '@hangar/core/src/paraglide/messages';
import { appStartedAt } from '../net/appStart';
import { holdDiagUploads } from '../net/diagHold';
import { clearBootSnapshot, loadBootSnapshot, saveBootSnapshot, type BootSnapshot, type SnapshotStorage } from './bootSnapshot';
import { raceWarmProbe } from './warmResumeProbe';

// Store vivo da lista de sessões. Um EventSource por servidor, refcount compartilhado, agregação via
// aggregateSessions (pura).
//
// Watchdog: o adapter mobile/src/net/sse.ts JÁ tem watchdog de 25s (fecha + onerror type
// timeout quando 25s sem evento; ping a cada ~10s rearma via wrap). Duplicar o relógio aqui
// fecharia o MESMO stream duas vezes e dispararia reconexão dupla. Este store CONFIA no
// adapter: não cria timer próprio de inatividade; apenas trata o onerror (inclui timeout do
// adapter) com backoff e rearma via evento 'ping' para que o wrap do adapter re-arme.

export interface SessionsState {
  rows: AggSession[];
  byServer: ServerBucket[];
  // conveniência para o que a Task descreve como Record<serverId, SessionInfo[]>
  byServerRecord: Record<string, AggSession[]>;
  /** Último evento `vault` de cada servidor; vale só enquanto o balde dele está sem erro. */
  vault: Record<string, VaultEvent>;
  /** Último evento `integrations_approvals` de cada servidor; limpo ao trocar token/desconectar. */
  integrationApprovals: Record<string, IntegrationApprovalEvent>;
  /** Último evento `whatsapp_outbox` de cada servidor (rascunhos pendentes); como o cofre, vale só com o balde sem erro. */
  whatsappOutbox: Record<string, WhatsAppOutboxEvent>;
  /** Último evento `login_expiring` de cada servidor: contas Claude com login vencendo; lista vazia = sem aviso. */
  loginExpiring: Record<string, LoginExpiringEvent>;
  /** Etiquetas de máquina e contas de cada servidor (evento `tags`); o valor de cada servidor só muda quando a etiqueta dele muda. */
  tags: Record<string, TagsEvent>;
  /** Chaves de aviso da CLI do Claude ignoradas em cada servidor (evento `notice_ignores`). */
  noticeIgnores: Record<string, string[]>;
  loading: boolean;
  servers: Server[];
  retain: () => () => void;
  reconnect: () => void;
  setForeground: (active: boolean) => void;
  markDeleting: (serverId: string, name: string) => void;
  unmarkDeleting: (serverId: string, name: string) => void;
}

// internas — fora do set() para não virar proxy
const slots = new Map<string, Slot>();
// Sem resposta boa o chaveiro deixa de valer; lista e etiquetas ficam.
// O início gravado da queda vale depois de reabrir: só uma lista boa (`endOutage`) o encerra.
const failedSlot = (id: string, error: string) => patchSlot(slots, id, { error, keyring: undefined, offlineSince: startOutage(id) });
const streams = new Map<string, ReturnType<typeof openSessionsStream>>();
const vaultRaw = new Map<string, string>();
const integrationApprovalsRaw = new Map<string, string>();
const whatsappOutboxRaw = new Map<string, string>();
const loginExpiringRaw = new Map<string, string>();
const workReviewsRaw = new Map<string, string>();
const benchRaw = new Map<string, string>();
// Último host do Connect que cada máquina anunciou: só a troca dispara a leitura de novo.
const connectHosts = new Map<string, string | null>();
// Última leitura do Connect pedida por máquina: a que voltar depois de outra mais nova não grava, não reabre nem esquece o host.
let connectReadSeq = 0;
const connectReads = new Map<string, number>();
const VAULT_STATES = new Set(['open', 'locked', 'absent', 'offline', 'key_lost']);
/** Campos guardados por máquina a partir de um evento da lista. */
type KeyedField = 'vault' | 'integrationApprovals' | 'whatsappOutbox' | 'loginExpiring';
type KeyedEvent<K extends KeyedField> = SessionsState[K] extends Record<string, infer E> ? E : never;

/** Evento `vault` torto devolve `null`; cartão sem id, interação ou tipo conhecido sai da lista. */
export function parseVaultEvent(data: string): VaultEvent | null {
  let raw: unknown;
  try { raw = JSON.parse(data); } catch { return null; }
  if (!raw || typeof raw !== 'object') return null;
  const { state, requests } = raw as { state?: unknown; requests?: unknown };
  if (state !== null && !VAULT_STATES.has(state as string)) return null;
  if (!Array.isArray(requests)) return null;
  const ok = requests.filter((r): r is VaultRequest => !!r && typeof r === 'object'
    && typeof (r as VaultRequest).id === 'string' && typeof (r as VaultRequest).interaction_id === 'string'
    && ((r as VaultRequest).kind === 'approve' || (r as VaultRequest).kind === 'entry'));
  return { state: state as VaultEvent['state'], requests: ok };
}
type ConnectionAttempt = { server: Server; generation: number; abort: AbortController; routing: boolean };
const connecting = new Map<string, ConnectionAttempt>();
const routeDeadlines = new WeakMap<Promise<void>, number>();
const failures = new Map<string, number>();
const retryAt = new Map<string, number>();
// Falha da lista não é necessariamente queda de rede; só lista SSE válida encerra este recuo.
const httpFailures = new Map<string, number>();
const httpRetryAt = new Map<string, number>();
const lastFailureHttp = new Map<string, boolean>();
// Só o próprio servidor, por `Retry-After`, estica a espera além da escada (`RETRY_DELAYS_MS`).
const RETRY_AFTER_MAX_MS = 1_800_000;
const MACHINE_OFF_FAILURES = 3;
const machineLooksOff = (id: string) => (httpFailures.get(id) ?? 0) >= MACHINE_OFF_FAILURES;
const PARKED_CHECK_FIRST_MS = 10_000;
const PARKED_CHECK_MS = 60_000;
const PARKED_CHECK_TIMEOUT_MS = 15_000;
let parkedCheckTimer: ReturnType<typeof setTimeout> | undefined;
const MACHINE_EVENTS_RETRY_MS = [5000, 10_000, 30_000, 60_000];
// O serviço não repete o mesmo host no stream aberto: a leitura do Connect que falhou depois do aviso se repete aqui.
const CONNECT_ROUTE_RETRY_MS = [2000, 10_000, 30_000];
let machineEvents: { source: EventSourceLike; key: string } | null = null;
let machineEventsTimer: ReturnType<typeof setTimeout> | undefined;
let machineEventsFailures = 0;
// A falha do serviço (stream ou leitura) já está no diário: só ping ou online do stream encerram a queda.
let machineEventsLogged = false;
let machineEventsSeq = 0;
// Conta (serviço e token) que o stream recusou com 401: só outra conta abre de novo.
let machineEventsRefused: string | null = null;
// Máquinas já tentadas pelo aviso de online nesta queda: o diário leva uma volta por queda, não uma por consulta.
const connectRetried = new Set<string>();
const refused = new Map<string, number>();
// Máquinas que mandaram diferença sobre um retrato que o app não tem: a conexão seguinte pede a lista sempre inteira.
const fullListOnly = new Set<string>();
const warmResumePending = new Set<string>();
// Janela curta de coalescência no warm resume com >1 servidor habilitado: evita N re-renders em cascata da Home.
export const WARM_RESUME_COALESCE_MS = 350;
let warmBatchPending = new Set<string>();
let warmBatchTimer: ReturnType<typeof setTimeout> | undefined;
let warmBatchDirty = false;
let warmBatchSet: ((p: Partial<SessionsState>) => void) | null = null;
let warmBatchGeneration = -1;
const retryTimers = new Map<string, ReturnType<typeof setTimeout>>();
let hidden = new Map<string, string | null>();
let serversCache: Server[] = [];
let snapshotStorage: SnapshotStorage | null = null;
let bootSnapshot: BootSnapshot | null = null;
let snapshotSaveTimer: ReturnType<typeof setTimeout> | undefined;
let snapshotDirty = false;
const SNAPSHOT_SAVE_DEBOUNCE_MS = 1_500;
let refs = 0;
let foreground = true;
let generation = 0;
let unsubServers: (() => void) | null = null;
let unsubRecovered: (() => void) | null = null;
let activeId: string | null = null;
let initialKickPending = true;
let appReadySettled = false;
let aggCache: Aggregate = { rows: [], byServer: [], loading: false };
// O aviso de tela vem de fora: o store não carrega o toast (e com ele o nativo) nos testes.
let pairNotice: (text: string) => void = () => {};
export function setPairNotice(fn: (text: string) => void) { pairNotice = fn; }
let machineDiscovery: (server: Server) => void = () => {};
export function setMachineDiscovery(fn: (server: Server) => void) { machineDiscovery = fn; }
// O computador que ligou pode ser um que ainda não está neste app.
let machineOnline: () => void = () => {};
export function setMachineOnline(fn: () => void) { machineOnline = fn; }
// A escolha de esconder as filhas mora na aparência, que também não entra nos testes do store.
let hideChildrenChoice: (server: Server, choice: HideChildrenChoice) => void = () => {};
export function setHideChildrenChoice(fn: (server: Server, choice: HideChildrenChoice) => void) { hideChildrenChoice = fn; }
// A conta do Connect guardada no aparelho vem de fora: o store não carrega o cofre da tela do Connect.
let connectAccount: () => Promise<AccountSession | null> = async () => null;
export function setConnectAccount(fn: () => Promise<AccountSession | null>) { connectAccount = fn; }
let storeGet: (() => SessionsState) | null = null;
let storeSet: ((p: Partial<SessionsState>) => void) | null = null;

function configureCooldown() {
  definirProtegido((id) => {
    const attempt = connecting.get(id);
    return !foreground || useServers.getState().activeId === id || (attempt !== undefined && !isCurrent(attempt));
  });
  definirSemPrazo((id) => useServers.getState().activeId === id);
}
configureCooldown();

function retryDelay(id: string) {
  const networkDelay = useServers.getState().activeId === id
    ? Math.max(0, (retryAt.get(id) ?? 0) - Date.now())
    : retryAfterMs(id);
  return Math.max(networkDelay, (httpRetryAt.get(id) ?? 0) - Date.now());
}

function refusedError(status: number) {
  return status === 403 ? m.lista_acesso_recusado() : `${m.sessao_erro_servidor()} (${status})`;
}

function hasServer(server: Server) {
  return serversCache.some((s) => s.id === server.id && s.baseUrl === server.baseUrl && s.token === server.token);
}

function isCurrent(attempt: ConnectionAttempt) {
  return foreground && refs > 0 && attempt.generation === generation && !attempt.abort.signal.aborted && hasServer(attempt.server);
}

function clearServerIntegrationApprovals(id: string) {
  integrationApprovalsRaw.delete(id);
  const current = useSessions.getState().integrationApprovals;
  if (id in current) {
    const rest = { ...current };
    delete rest[id];
    useSessions.setState({ integrationApprovals: rest });
  }
}

function disconnect(id: string, abortPending = true) {
  const stream = streams.get(id);
  streams.delete(id);
  stream?.close();
  clearTimeout(retryTimers.get(id));
  retryTimers.delete(id);
  const attempt = connecting.get(id);
  if (!abortPending && attempt && !attempt.routing) connecting.delete(id);
  if (abortPending) attempt?.abort.abort();
  clearServerIntegrationApprovals(id);
  forgetBenchFeed(id);
  esquecerRota(id);
}

// Sem o stream, o evento repetido da conexão seguinte tem de entrar, e a leitura HTTP passa a valer.
function forgetBenchFeed(id: string) {
  benchRaw.delete(id);
  staleBenchFeed(id);
}

function mergedSnapshotSlots(): Map<string, Slot> {
  const merged = new Map<string, Slot>();
  for (const s of serversCache) {
    if (refused.has(s.id)) continue;
    const live = slots.get(s.id);
    if (live?.sessions != null) {
      merged.set(s.id, live);
      continue;
    }
    const pending = bootSnapshot?.byServer[s.id];
    if (!live && pending?.length) {
      merged.set(s.id, { sessions: pending, error: null });
    }
  }
  return merged;
}

function persistSnapshotNow() {
  if (snapshotSaveTimer !== undefined) {
    clearTimeout(snapshotSaveTimer);
    snapshotSaveTimer = undefined;
  }
  snapshotDirty = false;
  if (!snapshotStorage) return;
  saveBootSnapshot(snapshotStorage, serversCache, mergedSnapshotSlots());
}

function flushSnapshotSave() {
  if (snapshotSaveTimer !== undefined) {
    clearTimeout(snapshotSaveTimer);
    snapshotSaveTimer = undefined;
  }
  if (!snapshotDirty || !snapshotStorage) return;
  snapshotDirty = false;
  saveBootSnapshot(snapshotStorage, serversCache, mergedSnapshotSlots());
}

function scheduleSnapshotSave() {
  if (!snapshotStorage) return;
  snapshotDirty = true;
  if (snapshotSaveTimer !== undefined) return;
  snapshotSaveTimer = setTimeout(() => {
    snapshotSaveTimer = undefined;
    if (!snapshotDirty || !snapshotStorage) return;
    snapshotDirty = false;
    saveBootSnapshot(snapshotStorage, serversCache, mergedSnapshotSlots());
  }, SNAPSHOT_SAVE_DEBOUNCE_MS);
}

function dropServerFromSnapshot(id: string) {
  if (bootSnapshot) {
    delete bootSnapshot.byServer[id];
    if (Object.keys(bootSnapshot.byServer).length === 0) bootSnapshot = null;
  }
  persistSnapshotNow();
}

function snapshotOverlay(ready: boolean): { servers: Server[]; slots: Map<string, Slot>; fromSnapshot: Set<string> } | null {
  if (!bootSnapshot) return null;
  if (!ready && serversCache.length === 0) {
    const servers: Server[] = bootSnapshot.servers.map((s) => ({ ...s, token: '' }));
    const overlaySlots = new Map<string, Slot>();
    const fromSnapshot = new Set<string>();
    for (const s of servers) {
      const list = bootSnapshot.byServer[s.id];
      if (!list?.length) continue;
      overlaySlots.set(s.id, { sessions: list, error: null });
      fromSnapshot.add(s.id);
    }
    return fromSnapshot.size > 0 ? { servers, slots: overlaySlots, fromSnapshot } : null;
  }
  if (ready && serversCache.length === 0) {
    bootSnapshot = null;
    if (snapshotStorage) clearBootSnapshot(snapshotStorage);
    return null;
  }
  const fromSnapshot = new Set<string>();
  const overlaySlots = new Map<string, Slot>(slots);
  for (const id of Object.keys(bootSnapshot.byServer)) {
    if (!serversCache.some((s) => s.id === id) || slots.has(id)) {
      delete bootSnapshot.byServer[id];
      continue;
    }
    const list = bootSnapshot.byServer[id];
    if (list?.length) {
      overlaySlots.set(id, { sessions: list, error: null });
      fromSnapshot.add(id);
    }
  }
  if (fromSnapshot.size === 0) {
    bootSnapshot = null;
    return null;
  }
  return { servers: serversCache, slots: overlaySlots, fromSnapshot };
}

function initialBootState(): Pick<SessionsState, 'rows' | 'byServer' | 'byServerRecord' | 'loading'> {
  if (!bootSnapshot) return { rows: [], byServer: [], byServerRecord: {}, loading: false };
  const overlay = snapshotOverlay(false);
  if (!overlay) return { rows: [], byServer: [], byServerRecord: {}, loading: false };
  const agg = aggregateSessions(overlay.servers, overlay.slots, hidden);
  const byServer = agg.byServer.map((b) => ({ ...b, loaded: false }));
  const byServerRecord: Record<string, AggSession[]> = {};
  for (const b of byServer) byServerRecord[b.server.id] = b.sessions;
  return { rows: agg.rows, byServer, byServerRecord, loading: false };
}

function pause() {
  cancelWarmBatch();
  flushSnapshotSave();
  generation++;
  clearTimeout(parkedCheckTimer);
  parkedCheckTimer = undefined;
  closeMachineEvents();
  for (const id of new Set([...streams.keys(), ...retryTimers.keys(), ...connecting.keys()])) disconnect(id, false);
}

const listAnswering = (id: string) => {
  const slot = slots.get(id);
  return !!slot?.sessions && !slot.error;
};

// Todas falhando é o túnel do aparelho; só outra máquina respondendo prova que esta está fora.
function shouldPark(id: string) {
  const server = serversCache.find((s) => s.id === id);
  return !!server && !server.invite && !lastFailureHttp.get(id) && machineLooksOff(id)
    && useServers.getState().activeId !== id
    && serversCache.some((other) => other.id !== id && listAnswering(other.id));
}

function scheduleParkedCheck(delay: number, get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  if (parkedCheckTimer !== undefined || !foreground || refs === 0) return;
  if (!serversCache.some((s) => isServerParked(s.id))) return;
  parkedCheckTimer = setTimeout(() => {
    parkedCheckTimer = undefined;
    void checkParkedServers(get, set);
  }, delay);
}

async function witnessSees(witness: Server, parked: Server) {
  try {
    const id = parked.lan?.id || parked.remote?.id || parked.id;
    const { estado } = await checkPeer(witness, parked.baseUrl, id, AbortSignal.timeout(PARKED_CHECK_TIMEOUT_MS));
    return estado !== 'falhou' && estado !== 'nao_configurado';
  } catch (error) {
    registrarDiag({ evento: 'servidor.checagem_falhou', nivel: 'aviso', tela: 'lista', operacao: parked.id, alvo: targetOf(parked.id),
      codigo: error instanceof Error ? error.name : 'erro', classe: errorClass(error) });
    return false;
  }
}

const targetOf = (id: string): 'self' | 'peer' => useServers.getState().activeId === id ? 'self' : 'peer';

// A pergunta vai às máquinas ligadas: nenhum pacote sai do aparelho para a máquina parada.
async function checkParkedServers(get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  const witnesses = serversCache.filter((s) => !s.invite && listAnswering(s.id));
  for (const s of serversCache.filter((server) => isServerParked(server.id))) {
    for (const witness of witnesses) {
      if (!await witnessSees(witness, s)) continue;
      if (isServerParked(s.id)) {
        registrarDiag({ evento: 'servidor.voltou', tela: 'lista', operacao: s.id, alvo: targetOf(s.id) });
        retentarAgora(s.id);
      }
      break;
    }
  }
  scheduleParkedCheck(PARKED_CHECK_MS, get, set);
}

const connectHostOf = (s: Server) => {
  try { return s.connect?.url ? new URL(s.connect.url).hostname.toLowerCase() : null; } catch { return null; }
};

// Queda de rede (sem resposta HTTP) de máquina com rota do Connect: o serviço avisa quando o túnel dela volta.
// Vale até a resposta, não só com a tentativa agendada: a tentativa em curso não fecha e reabre o stream.
function waitingOnNetwork(s: Server) {
  return !s.invite && !!connectHostOf(s) && !lastFailureHttp.get(s.id) && (failures.has(s.id) || isServerParked(s.id));
}

// A espera e o recuo sobrevivem ao fechamento: máquina que cai e volta não reabre o stream antes da hora.
function closeMachineEvents() {
  machineEventsSeq++;
  const current = machineEvents;
  machineEvents = null;
  current?.source.close();
}

/** A conta do Connect mudou (saiu ou entrou outra): o stream da anterior fecha já, sem esperar a próxima conferência. */
export function connectAccountChanged() {
  closeMachineEvents();
  if (storeGet && storeSet) syncMachineEvents(storeGet, storeSet);
}

// Um stream na conta do Connect enquanto alguma máquina espera, em primeiro plano. Sem conta no aparelho, nada.
function syncMachineEvents(get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  if (!foreground || refs === 0 || !serversCache.some(waitingOnNetwork)) {
    closeMachineEvents();
    return;
  }
  const seq = ++machineEventsSeq;
  void connectAccount().catch(() => null).then((account) => {
    if (seq !== machineEventsSeq) return;
    if (!account || !foreground || refs === 0 || !serversCache.some(waitingOnNetwork)) {
      closeMachineEvents();
      return;
    }
    const key = `${account.serviceUrl}\n${account.token}`;
    if (machineEvents?.key === key || machineEventsRefused === key) return;
    machineEventsRefused = null;
    if (machineEvents) closeMachineEvents();
    if (machineEventsTimer === undefined) openMachineEventsStream(account, key, get, set);
  });
}

// A VPS fora não é a máquina: só a primeira falha seguida vai ao diário.
function machineEventsFailed(error: unknown) {
  if (!machineEventsLogged) registrarDiag({ evento: 'servidor.checagem_falhou', nivel: 'aviso', tela: 'lista', codigo: 'connect_events',
    classe: errorClass(error) });
  machineEventsLogged = true;
}

function openMachineEventsStream(account: AccountSession, key: string, get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  const failed = (status: number) => {
    machineEventsFailed({ status });
    if (status === 401) {
      machineEventsRefused = key;
      return;
    }
    const delay = MACHINE_EVENTS_RETRY_MS[Math.min(machineEventsFailures, MACHINE_EVENTS_RETRY_MS.length - 1)];
    machineEventsFailures++;
    machineEventsTimer = setTimeout(() => {
      machineEventsTimer = undefined;
      syncMachineEvents(get, set);
    }, delay);
  };
  let source: EventSourceLike;
  try {
    source = openMachineEvents(account);
  } catch {
    failed(0);
    return;
  }
  const current = { source, key };
  machineEvents = current;
  const live = () => machineEvents === current;
  const healthy = () => {
    machineEventsFailures = 0;
    machineEventsLogged = false;
  };
  // Sem ouvir o ping, o vigia do adaptador fecharia o stream calado.
  source.addEventListener('ping', () => {
    if (live()) healthy();
  });
  source.addEventListener('online', (e) => {
    if (!live()) return;
    healthy();
    const event = parseMachineOnline(e.data);
    if (!event) return;
    retryOnlineMachine(event.host.toLowerCase(), get, set);
    machineOnline();
  });
  // O aviso que saiu antes de o stream abrir (ou depois que o serviço o fechou por atraso) não chega por ele.
  // A leitura espera a abertura: o serviço inscreve o stream antes de responder, então nada cai entre os dois.
  source.addEventListener('open', () => {
    if (!live()) return;
    listMachines(account).then((machines) => {
      if (!live()) return;
      for (const machine of machines) if (machine.online) retryOnlineMachine(machine.host.toLowerCase(), get, set);
    }).catch((error: unknown) => {
      // A leitura de um stream que já fechou não conta como falha do atual.
      if (live()) machineEventsFailed(error);
    });
  });
  source.onerror = (event) => {
    if (!live()) return;
    machineEvents = null;
    source.close();
    const status = (event as { xhrStatus?: number } | null)?.xhrStatus ?? 0;
    failed(Number.isInteger(status) && status >= 100 && status <= 599 ? status : 0);
  };
}

// A espera longa não martela máquina desligada; quem a encurta é o Connect dizendo que o túnel dela entrou.
function retryOnlineMachine(host: string, get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  for (const s of serversCache.filter(waitingOnNetwork)) {
    if (connectHostOf(s) !== host) continue;
    if (!connectRetried.has(s.id)) registrarDiag({ evento: 'servidor.voltou', tela: 'lista', operacao: s.id, alvo: targetOf(s.id), codigo: 'connect_online' });
    connectRetried.add(s.id);
    retryNow(s.id, get, set);
  }
}

function retryNow(id: string, get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  clearTimeout(retryTimers.get(id));
  retryTimers.delete(id);
  retryAt.delete(id);
  httpRetryAt.delete(id);
  retentarAgora(id);
  if (!streams.has(id) && !connecting.has(id)) connect(serversCache, get, set, id);
}

// Uma máquina que volta da queda de rede é o sinal de que a rede do aparelho voltou: as outras não esperam o prazo.
function retryAfterNetworkReturn(recovered: string, get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  for (const s of serversCache) {
    if (s.id !== recovered && retryTimers.has(s.id) && lastFailureHttp.get(s.id) === false) retryNow(s.id, get, set);
  }
}

function scheduleRetry(id: string, get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  if (!foreground || refs === 0 || retryTimers.has(id)) return;
  if (shouldPark(id)) {
    parkServer(id);
    // Vai ao diário da máquina aberta no app: `alvo` diz se quem parou foi ela ou outra cadastrada.
    registrarDiag({ evento: 'servidor.parado', nivel: 'aviso', tela: 'lista', operacao: id, codigo: 'server_parked', alvo: targetOf(id) });
    scheduleParkedCheck(PARKED_CHECK_MS, get, set);
    syncMachineEvents(get, set);
    return;
  }
  const delay = retryDelay(id);
  const servidor = serversCache.find((s) => s.id === id);
  if (servidor) registrarDiag({ evento: 'lista.retentativa', tela: 'lista', espera_ms: delay }, servidor.baseUrl);
  clearTimeout(retryTimers.get(id));
  retryTimers.set(
    id,
    setTimeout(() => {
      retryTimers.delete(id);
      if (foreground && refs > 0 && serversCache.some((s) => s.id === id)) {
        connect(serversCache, get, set, id);
      }
    }, delay),
  );
  syncMachineEvents(get, set);
}

// Cada publicação traz o JSON do servidor inteiro: sem reaproveitar o que não mudou, toda linha
// ganha objeto novo e o memo do SessionRow não segura nada.
const sessionJson = new WeakMap<SessionInfo, string>();
function reuseUnchanged(prev: SessionInfo[] | null | undefined, next: SessionInfo[]): SessionInfo[] {
  const byName = new Map((prev ?? []).map((p) => [p.name, p]));
  const out = next.map((item) => {
    const old = byName.get(item.name);
    // A diferença já traz o mesmo objeto na linha que não mudou.
    if (item === old) return item;
    const json = JSON.stringify(item);
    if (old && sessionJson.get(old) === json) return old;
    sessionJson.set(item, json);
    return item;
  });
  return prev && prev.length === out.length && out.every((row, i) => row === prev[i]) ? prev : out;
}

let stableRows = new Map<string, AggSession>();
function sameRow(a: AggSession, b: AggSession): boolean {
  const ka = Object.keys(a) as (keyof AggSession)[];
  return ka.length === Object.keys(b).length && ka.every((k) => a[k] === b[k]);
}
function stabilizeRows(agg: { rows: AggSession[]; byServer: ServerBucket[] }) {
  const next = new Map<string, AggSession>();
  const seen = new Map<AggSession, AggSession>();
  const keep = (row: AggSession) => {
    let out = seen.get(row);
    if (out) return out;
    const key = `${row.serverId}::${row.name}::${row.outside ? 'outside' : ''}`;
    const prev = stableRows.get(key);
    out = prev && sameRow(prev, row) ? prev : row;
    seen.set(row, out);
    next.set(key, out);
    return out;
  };
  const byServer = agg.byServer.map((b) => ({ ...b, sessions: b.sessions.map(keep) }));
  const rows = agg.rows.map(keep);
  stableRows = next;
  return { rows, byServer };
}

function cancelWarmBatch() {
  if (warmBatchTimer !== undefined) {
    clearTimeout(warmBatchTimer);
    warmBatchTimer = undefined;
  }
  warmBatchPending.clear();
  warmBatchDirty = false;
  warmBatchSet = null;
  warmBatchGeneration = -1;
}

function flushWarmBatch() {
  const targetSet = warmBatchSet;
  const dirty = warmBatchDirty;
  cancelWarmBatch();
  if (dirty && targetSet) recompute(targetSet);
}

function startWarmBatch(serverIds: string[], set: (p: Partial<SessionsState>) => void, batchGeneration: number) {
  cancelWarmBatch();
  if (serverIds.length <= 1) return;
  warmBatchPending = new Set(serverIds);
  warmBatchSet = set;
  warmBatchDirty = false;
  warmBatchGeneration = batchGeneration;
  warmBatchTimer = setTimeout(flushWarmBatch, WARM_RESUME_COALESCE_MS);
}

function markWarmBatchServerDone(serverId: string, attemptGeneration: number) {
  if (warmBatchTimer === undefined || attemptGeneration !== warmBatchGeneration) return;
  warmBatchPending.delete(serverId);
  if (warmBatchPending.size === 0) flushWarmBatch();
}

function recomputeFromServer(set: (p: Partial<SessionsState>) => void, serverId: string, settled: boolean, attemptGeneration: number) {
  if (warmBatchTimer === undefined || attemptGeneration !== warmBatchGeneration) {
    recompute(set);
    return;
  }
  warmBatchDirty = true;
  warmBatchSet = set;
  if (settled) warmBatchPending.delete(serverId);
  if (warmBatchPending.size === 0) flushWarmBatch();
}

function recompute(set: (p: Partial<SessionsState>) => void) {
  hidden = sweepHidden(hidden, slots);
  const overlay = snapshotOverlay(useServers.getState().ready);
  const rawAgg = overlay
    ? aggregateSessions(overlay.servers, overlay.slots, hidden)
    : aggregateSessions(serversCache, slots, hidden);
  const agg = overlay
    ? {
        ...rawAgg,
        byServer: rawAgg.byServer.map((b) => (overlay.fromSnapshot.has(b.server.id) ? { ...b, loaded: false } : b)),
        loading: rawAgg.rows.length > 0 ? false : rawAgg.loading,
      }
    : rawAgg;
  aggCache = { ...stabilizeRows(placeExternalRows(agg)), loading: agg.loading };
  const answered = new Set<string>();
  const known = new Set<string>();
  const present = new Set(aggCache.rows.map((row) => `${row.serverId}::${row.name}::${row.outside ? 'outside' : ''}`));
  let trackedRows: (SessionInfo & { serverId: string; outside?: AggSession['outside'] })[] | null = null;
  for (const s of serversCache) {
    known.add(s.id);
    const slot = slots.get(s.id);
    if (slot?.sessions != null && slot.error !== 'offline') {
      answered.add(s.id);
      for (const session of slot.sessions) {
        if (hidden.has(`${s.id}::${session.name}`)) continue;
        // Sessão omitida por deduplicação global continua viva no segundo servidor: mantém e atualiza o resumo dela.
        if (!present.has(`${s.id}::${session.name}::`)) {
          if (!trackedRows) trackedRows = aggCache.rows.slice();
          trackedRows.push({ ...session, serverId: s.id });
        }
      }
    }
  }
  trackSessionSummaries(trackedRows ?? aggCache.rows, answered, known, serverIdents(serversCache));
  if (answered.size > 0) scheduleSnapshotSave();
  const byServerRecord: Record<string, AggSession[]> = {};
  for (const b of aggCache.byServer) byServerRecord[b.server.id] = b.sessions;
  const tags: Record<string, TagsEvent> = {};
  for (const [id, slot] of slots) if (slot.tags) tags[id] = slot.tags;
  set({
    rows: aggCache.rows,
    byServer: aggCache.byServer,
    byServerRecord,
    tags,
    loading: aggCache.loading,
    servers: serversCache,
  });
  pairsMaybeChanged();
  reportAppReady();
}

// Uma vez por execução, com a primeira lista do servidor ativo; se ela falhou, a execução não conta.
function reportAppReady() {
  if (appReadySettled) return;
  const saved = useServers.getState();
  if (!saved.ready) return;
  // Sem servidor salvo a espera é o pareamento, não a abertura do app.
  if (!saved.activeId) { appReadySettled = true; return; }
  const server = serversCache.find((s) => s.id === saved.activeId);
  const slot = server && slots.get(server.id);
  if (!server || !slot || (!slot.error && !slot.sessions)) return;
  appReadySettled = true;
  if (!slot.error) registrarDiag({ evento: 'app.pronto', ms: Math.round(performance.now() - appStartedAt), route: routeLabel(server),
    servers: saved.servers.filter((s) => !s.ephemeral && !s.removed).length }, server.baseUrl);
}

// Os pares nas linhas próprias dizem quando reler `/api/external-pairs`; o laço é o do core.
function pairsMaybeChanged() {
  if (!foreground || refs === 0 || !storeGet || !storeSet) return;
  void pairSync.refresh(serversCache.filter((s) => !s.disabled), (id) => slots.get(id)?.sessions);
}

function newPairSync() {
  return createExternalPairSync({
    read: listExternalPairs,
    apply: (all) => useServers.getState().applyPairs(all),
    attach: (entry, token) => attachGuest(entry, token).catch((error: unknown) => {
      registrarDiag({ evento: 'lista.falhou', nivel: 'erro', tela: 'lista', codigo: 'par_attach',
        detalhe: error instanceof Error ? error.name : 'erro' }, entry.baseUrl);
      throw error;
    }),
    onLeft: (p) => pairNotice(m.pair_left_notice({ dono: p.owner })),
    // A espera da lista de fora vem das falhas de quando ela não abria: volta já.
    onBack: (entry) => { if (storeGet && storeSet) retryNow(entry.id, storeGet, storeSet); },
    onAttached: (entry) => {
      disconnect(entry.id);
      if (storeGet && storeSet) connect(serversCache, storeGet, storeSet);
    },
  });
}
let pairSync = newPairSync();

/** "Sair"/"Desfazer" pelo próprio menu: o par sumir em seguida não é a outra pessoa saindo. */
export function markLeavingPair(alias: string, session: string): () => void {
  return pairSync.markLeaving(alias, session);
}

/** Pares cuja ponta é esta sessão, pela última leitura: sair do grupo os desfaz para todos. */
export function anchoredPairs(serverId: string, name: string): ExternalPair[] {
  return pairSync.anchored(serverId, name);
}

function connect(list: Server[], get: () => SessionsState, set: (p: Partial<SessionsState>) => void, onlyId?: string): Server[] {
  const started: Server[] = [];
  for (const id of slots.keys()) if (!list.some((s) => s.id === id)) slots.delete(id);
  if (!foreground || refs === 0) { recompute(set); return started; }
  for (const s of list) {
    if (onlyId !== undefined && s.id !== onlyId) continue;
    // Recusa não muda por insistir; só a pessoa ou uma credencial nova liberam a conexão.
    const status = refused.get(s.id);
    if (status !== undefined) {
      slots.set(s.id, { sessions: null, error: refusedError(status) });
      continue;
    }
    if (s.inviteEnded) continue;
    if (isServerParked(s.id)) {
      slots.set(s.id, failedSlot(s.id, 'offline'));
      continue;
    }
    if (streams.has(s.id) || retryTimers.has(s.id) || connecting.has(s.id)) continue;
    if (retryDelay(s.id) > 0) {
      slots.set(s.id, failedSlot(s.id, lastFailureHttp.get(s.id) ? m.sessao_erro_servidor() : 'offline'));
      scheduleRetry(s.id, get, set);
      continue;
    }
    if (estaDesligado(s.id)) slots.set(s.id, failedSlot(s.id, 'offline'));
    const attempt = { server: { ...s }, generation, abort: new AbortController(), routing: true };
    connecting.set(s.id, attempt);
    started.push(s);
    void synchronize(attempt, get, set);
  }
  if (started.length > 0 && !appReadySettled) holdDiagUploads();
  recompute(set);
  return started;
}

async function synchronize(attempt: ConnectionAttempt, get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  const s = attempt.server;
  let countedFailure = false;
  let countedHttpFailure = false;
  let discovered = false;
  let connectChecked = false;
  // Uma leitura desta conexão já achou a rota do Connect: o primeiro aviso do host não precisa de outra.
  let connectFound = false;
  let connectRetry: ReturnType<typeof setTimeout> | undefined;
  let connectRetries = 0;
  // O retrato sobre o qual a próxima diferença vale: o do GET e, depois, o de cada quadro.
  let listed: ListSnapshot | null = null;
  const failed = (alreadyCounted = false) => {
    if (countedFailure) return;
    countedFailure = true;
    const count = Math.min((failures.get(s.id) ?? 0) + 1, 6);
    failures.set(s.id, count);
    retryAt.set(s.id, Date.now() + Math.min(30_000, 1000 * 2 ** (count - 1)));
    // O probe já contou a falha REST; SSE sem resposta é a mesma tentativa.
    if (!alreadyCounted) registrarFalha(s.id);
  };
  const answered = () => {
    countedFailure = false;
    connectRetried.delete(s.id);
    failures.delete(s.id);
    retryAt.delete(s.id);
    registrarSucesso(s.id);
    if (machineEvents || machineEventsTimer !== undefined) syncMachineEvents(get, set);
  };
  const httpFailed = (retryAfter?: string | null) => {
    if (countedHttpFailure) return;
    countedHttpFailure = true;
    const count = Math.min((httpFailures.get(s.id) ?? 0) + 1, RETRY_DELAYS_MS.length);
    httpFailures.set(s.id, count);
    const value = retryAfter?.trim() ?? '';
    const requested = /^\d+$/.test(value) ? Number(value) * 1000 : Date.parse(value) - Date.now();
    const delay = Math.min(RETRY_AFTER_MAX_MS,
      Math.max(RETRY_DELAYS_MS[count - 1], Number.isNaN(requested) ? 0 : requested));
    httpRetryAt.set(s.id, Date.now() + delay);
  };
  const refreshRemote = () => {
    const current = useServers.getState().servers.find((server) => server.id === s.id);
    if (current && !current.invite && current.lan?.id && !current.remote) {
      void discoverRemoteRoute(current).then((remote) => {
        if (remote && isCurrent(attempt)) useServers.getState().rememberRemote(current.id, remote, current);
      });
    }
  };
  // Trocar o token reconecta o servidor; a rota do Connect é aprendida na conexão seguinte e reabre a lista por ela.
  // `returned`: o túnel acabou de voltar, e a rota em uso foi decidida sem ele.
  const refreshConnect = (returned = false, retry?: () => void) => {
    const current = useServers.getState().servers.find((server) => server.id === s.id);
    if (!current?.lan?.id) return;
    const read = ++connectReadSeq;
    connectReads.set(s.id, read);
    const latest = () => connectReads.get(s.id) === read;
    void upgradeToDevice(current).then(async (server) => {
      if (server.credential !== current.credential) {
        useServers.getState().rememberDevice(current.id, server, current);
        return;
      }
      const route = await discoverConnectRoute(server);
      if (!latest()) return;
      // Sem rota ainda (o alcance pode chegar depois do evento): o mesmo host, quando vier de novo, tenta outra vez.
      if (!route) connectHosts.delete(s.id);
      if (!route && isCurrent(attempt)) retry?.();
      if (!route || !isCurrent(attempt)) return;
      const learned = useServers.getState().rememberConnect(server.id, route, server);
      connectFound = true;
      // Connect já gravado: só reabre fora da rede local e do próprio Connect, que já vencem a decisão.
      const stale = returned && server.connect?.url === route.url && routeKind(server) !== 'local' && routeKind(server) !== 'connect';
      if (learned || stale) {
        disconnect(s.id);
        connect(serversCache, get, set, s.id);
      }
    }).catch((error: unknown) => {
      if (!latest()) return;
      connectHosts.delete(s.id);
      registrarDiag({ evento: 'connect.rota_nao_gravada', nivel: 'aviso', tela: 'lista', operacao: s.id, codigo: 'connect_route_store_failed',
        classe: errorClass(error) });
    });
  };
  const receivedList = () => {
    const networkReturned = lastFailureHttp.get(s.id) === false;
    endOutage(s.id);
    countedHttpFailure = false;
    httpFailures.delete(s.id);
    httpRetryAt.delete(s.id);
    lastFailureHttp.delete(s.id);
    answered();
    useServers.getState().reactivateDevice(s.id);
    if (!discovered) {
      discovered = true;
      machineDiscovery(s);
    }
    refreshRemote();
    if (!connectChecked) {
      connectChecked = true;
      refreshConnect();
    }
    if (networkReturned) retryAfterNetworkReturn(s.id, get, set);
  };
  const rejected = (status: number) => {
    if (s.invite && (status === 401 || status === 410)) {
      useServers.getState().markEnded(s.id);
      slots.delete(s.id);
      recomputeFromServer(set, s.id, true, attempt.generation);
      return true;
    }
    if (!s.invite && status === 401) {
      useServers.getState().markInvalid(s.id, s.token);
      // Mesmo token depois do 401 é aparelho desligado: espera Reconectar ou a volta ao app, sem insistir.
      if (useServers.getState().servers.some((server) => server.id === s.id && server.token === s.token)) {
        refused.set(s.id, status);
        slots.set(s.id, { sessions: null, error: refusedError(status) });
        dropServerFromSnapshot(s.id);
        recomputeFromServer(set, s.id, true, attempt.generation);
      } else {
        dropServerFromSnapshot(s.id);
        markWarmBatchServerDone(s.id, attempt.generation);
      }
      return true;
    }
    if (status === 403) {
      refused.set(s.id, status);
      slots.set(s.id, { sessions: null, error: refusedError(status) });
      dropServerFromSnapshot(s.id);
      recomputeFromServer(set, s.id, true, attempt.generation);
      return true;
    }
    return false;
  };
  try {
    if (!rotaDecidida(s.id)) {
      const route = decidirRota(s);
      const deadline = routeDeadlines.get(route) ?? Date.now() + routeWaitMs(s);
      routeDeadlines.set(route, deadline);
      let timer: ReturnType<typeof setTimeout> | undefined;
      try {
        // O fetch pode ignorar o abort; o prazo corta a espera, não a decisão compartilhada.
        const timedOut = await Promise.race([
          route.then(() => {
            if (!hasServer(s)) esquecerRota(s.id);
            return false;
          }),
          new Promise<boolean>((resolve) => { timer = setTimeout(() => resolve(true), Math.max(0, deadline - Date.now())); }),
        ]);
        if (timedOut && isCurrent(attempt)) {
          esquecerRota(s.id);
          registrarDiag({ evento: 'rota.falhou', nivel: 'aviso', codigo: 'route_timeout' }, s.baseUrl);
          if (baseOf(s) === UNCONFIRMED_BASE) throw new Error('server_identity_unconfirmed');
        }
      } finally {
        clearTimeout(timer);
      }
    }
    attempt.routing = false;
    if (!isCurrent(attempt)) return;
    let httpResponse = false;
    let headersReceived = false;
    const inicio = Date.now();
    const warmRace = warmResumePending.delete(s.id);
    try {
      const probeSignal = comTeto(attempt.abort.signal, 4000);
      type ProbeOutcome = { response: Response; sessions?: SessionInfo[]; bodyError?: unknown };
      // Lê o corpo JSON ainda sob o teto da sonda/corrida: no Android/iOS, cabeçalho recebido com
      // corpo travado não dispara timeout nativo e deixaria `connecting` preso indefinidamente.
      const readProbe = async (signal: AbortSignal, headers?: Record<string, string>): Promise<ProbeOutcome> => {
        const response = await probeServerResponse(s, '/api/sessions?list_delta=1', headers ? { signal, headers } : { signal });
        headersReceived = true;
        if (!response.ok) return { response };
        try {
          const sessions = await response.json() as SessionInfo[];
          return { response, sessions };
        } catch (bodyError) {
          // SyntaxError (HTML de portal cativo/proxy em 200 OK) é erro de resposta HTTP, não queda de rede.
          if (bodyError instanceof SyntaxError) return { response, bodyError };
          throw bodyError;
        }
      };
      const outcome = warmRace
        ? await raceWarmProbe({
            signal: probeSignal,
            run: ({ signal, headers }) => readProbe(signal, headers),
          })
        : await readProbe(probeSignal);
      if (!isCurrent(attempt)) return;
      const { response } = outcome;
      httpResponse = true;
      answered();
      if (rejected(response.status)) return;
      if (!response.ok) {
        httpFailed(response.status === 429 ? response.headers?.get('Retry-After') : null);
        throw new Error(String(response.status));
      }
      if (outcome.bodyError !== undefined) throw outcome.bodyError;
      const sessions = outcome.sessions;
      if (!Array.isArray(sessions)) throw new Error('invalid_sessions');
      endOutage(s.id);
      listed = { seq: response.headers?.get('x-hangar-list-rev') ?? null, rows: reuseUnchanged(slots.get(s.id)?.sessions, sessions) };
      slots.set(s.id, patchSlot(slots, s.id, { sessions: listed.rows, error: null, keyring: undefined }));
      recomputeFromServer(set, s.id, true, attempt.generation);
    } catch (error) {
      if (!isCurrent(attempt)) return;
      lastFailureHttp.set(s.id, httpResponse);
      // Só o tipo do erro: a mensagem pode trazer trecho do corpo (JSON inválido) ou o nome da máquina.
      const status = httpResponse && error instanceof Error && /^\d{3}$/.test(error.message) ? error.message : null;
      registrarDiag({ evento: 'lista.falhou', nivel: 'erro', tela: 'lista', codigo: status ?? 'sincronia',
        detalhe: `${httpResponse ? 'resposta' : 'conexao'}: ${error instanceof Error ? error.name : 'erro'}`,
        ms: Date.now() - inicio }, s.baseUrl);
      if (!httpResponse) {
        // Se cabeçalhos já tinham chegado, `probeServerResponse` marcou sucesso; falha posterior no corpo
        // precisa contabilizar a falha no esfriamento (`alreadyCounted = false`).
        failed(!headersReceived);
        // REST lento ainda se recupera pelo SSE; máquina desligada só ganharia mais uma conexão.
        if (machineLooksOff(s.id) && useServers.getState().activeId !== s.id) httpFailed();
      }
      slots.set(s.id, failedSlot(s.id, httpResponse ? m.sessao_erro_servidor() : 'offline'));
      recomputeFromServer(set, s.id, true, attempt.generation);
      if (countedHttpFailure) {
        esquecerRota(s.id);
        scheduleRetry(s.id, get, set);
        return;
      }
    }
    // O aparelho só alimenta a dica do celular no desktop: cofre que não responde não segura a lista ao vivo. Aberta
    // sem ele, o primeiro acesso fica para a próxima reabertura da lista. Convite não manda o aparelho: não espera.
    let identityTimer: ReturnType<typeof setTimeout> | undefined;
    const identityLate = s.invite ? false : await Promise.race([
      deviceIdentityReady().then(() => false),
      new Promise<boolean>((resolve) => { identityTimer = setTimeout(() => resolve(true), 3000); }),
    ]).finally(() => clearTimeout(identityTimer));
    if (!isCurrent(attempt)) return;
    if (identityLate) registrarDiag({ evento: 'aparelho.atrasou', nivel: 'aviso', tela: 'lista', codigo: 'device_identity_timeout' }, s.baseUrl);
    const es = openSessionsStream(s, undefined, fullListOnly.delete(s.id) ? undefined : { rev: listed?.seq });
    const active = () => isCurrent(attempt) && streams.get(s.id) === es;
    let falhaDados = false;
    // ping mantém o watchdog do adapter vivo (wrap rearma). Sem listener,
    // ping não rearma e o adapter fecharia stream saudável.
    es.addEventListener('ping', () => {
      if (!active()) return;
      answered();
      if (discovered) refreshRemote();
    });
    es.addEventListener('sessions', (e) => {
      if (!active()) return;
      answered();
      try {
        const next = applyListFrame(e.data, listed);
        if (!next) {
          registrarDiag({ evento: 'lista.falhou', nivel: 'aviso', tela: 'lista', codigo: 'list_base_unknown' }, s.baseUrl);
          fullListOnly.add(s.id);
          disconnect(s.id);
          connect(serversCache, get, set, s.id);
          return;
        }
        receivedList();
        listed = { seq: next.seq, rows: reuseUnchanged(slots.get(s.id)?.sessions, next.rows) };
        slots.set(s.id, patchSlot(slots, s.id, { sessions: listed.rows, error: null }));
        if (falhaDados) registrarDiag({ evento: 'lista.voltou', tela: 'lista' }, s.baseUrl);
        falhaDados = false;
      } catch {
        falhaDados = true;
        registrarDiag({ evento: 'lista.falhou', nivel: 'erro', tela: 'lista', codigo: 'json_invalido' }, s.baseUrl);
        slots.set(s.id, patchSlot(slots, s.id, { error: m.sessao_erro_servidor() }));
      }
      recomputeFromServer(set, s.id, true, attempt.generation);
    });
    es.addEventListener('list_error', () => {
      if (!active()) return;
      answered();
      falhaDados = true;
      registrarDiag({ evento: 'lista.falhou', nivel: 'erro', tela: 'lista', codigo: 'produtor_falhou' }, s.baseUrl);
      // Resposta viva, só o produtor falhou. Com linhas na tela a falha é só do diário (um erro
      // anterior sai: o servidor respondeu); sem lista, a pessoa não vê sessão nenhuma e o erro fica.
      const slot = slots.get(s.id);
      const sessions = slot?.sessions ?? null;
      if (sessions?.length && !slot?.error) return;
      slots.set(s.id, patchSlot(slots, s.id, { sessions, error: sessions?.length ? null : m.sessao_erro_servidor() }));
      recomputeFromServer(set, s.id, true, attempt.generation);
    });
    // Chaveiro `login` da máquina: chega na conexão e a cada troca; frame torto mantém o último.
    es.addEventListener('keyring', (e) => {
      if (!active()) return;
      answered();
      let state: unknown;
      try { state = (JSON.parse(e.data) as { state?: unknown } | null)?.state; } catch { return; }
      if (state !== 'locked' && state !== 'unlocked' && state !== 'absent') return;
      const slot = slots.get(s.id);
      if (slot?.keyring === state) return;
      slots.set(s.id, patchSlot(slots, s.id, { keyring: state }));
      recomputeFromServer(set, s.id, false, attempt.generation);
    });
    // Evento guardado por máquina: chega na conexão e a cada troca. Repetido ou torto mantém o último.
    const listenKeyed = <K extends KeyedField>(name: string, raw: Map<string, string>, parse: (data: string) => KeyedEvent<K> | null, field: K) => {
      es.addEventListener(name, (e) => {
        if (!active()) return;
        answered();
        const data: string = e.data;
        if (raw.get(s.id) === data) return;
        const event = parse(data);
        if (!event) return;
        raw.set(s.id, data);
        set({ [field]: { ...get()[field], [s.id]: event } } as unknown as Pick<SessionsState, K>);
      });
    };
    // Cofre: estado e pedidos abertos.
    listenKeyed('vault', vaultRaw, parseVaultEvent, 'vault');
    // Remove aprovações da conexão anterior antes de reconectar ou ao cair o stream.
    const dropIntegrationApprovals = () => {
      integrationApprovalsRaw.delete(s.id);
      if (s.id in get().integrationApprovals) {
        const { [s.id]: _dropped, ...integrationApprovals } = get().integrationApprovals;
        set({ integrationApprovals });
      }
    };
    dropIntegrationApprovals();
    // Aprovações de integrações MCP.
    listenKeyed('integrations_approvals', integrationApprovalsRaw, parseIntegrationApprovalEvent, 'integrationApprovals');
    // Rascunhos de WhatsApp pendentes.
    listenKeyed('whatsapp_outbox', whatsappOutboxRaw, parseWhatsAppOutboxEvent, 'whatsappOutbox');
    // Logins Claude vencendo: relido no servidor a cada minuto, chega só quando muda.
    listenKeyed('login_expiring', loginExpiringRaw, parseLoginExpiringEvent, 'loginExpiring');
    // Etiquetas da máquina e das contas: chegam na conexão e a cada troca. Repetido ou torto mantém as últimas.
    es.addEventListener('tags', (e) => {
      if (!active()) return;
      answered();
      const data: string = e.data;
      if (slots.get(s.id)?.tagsRaw === data) return;
      const tags = parseTagsEvent(data);
      if (!tags) return;
      slots.set(s.id, patchSlot(slots, s.id, { tags, tagsRaw: data }));
      recomputeFromServer(set, s.id, false, attempt.generation);
    });
    // Avisos ignorados da máquina: chegam na conexão e a cada troca. Torto mantém a última lista.
    es.addEventListener('notice_ignores', (e) => {
      if (!active()) return;
      answered();
      const keys = parseNoticeIgnores(e.data);
      if (keys) setNoticeIgnores(s.id, keys);
    });
    // Escolha de esconder as filhas, a mesma em todas as máquinas: chega na conexão e a cada troca.
    es.addEventListener('hide_children', (e) => {
      if (!active()) return;
      answered();
      const choice = parseHideChildren(e.data);
      if (choice) hideChildrenChoice(s, choice);
    });
    // Connect conferido de fora: chega na conexão e a cada troca. Host novo relê o alcance já, sem esperar a guardada.
    es.addEventListener('connect', (e) => {
      if (!active()) return;
      answered();
      const event = parseConnectEvent(e.data);
      if (!event) return;
      const known = connectHosts.has(s.id);
      const previous = connectHosts.get(s.id);
      connectHosts.set(s.id, event.host);
      // Aviso novo: a repetição da leitura do anterior acaba aqui.
      clearTimeout(connectRetry);
      connectRetries = 0;
      if (!event.host || (known && previous === event.host)) return;
      // Primeiro aviso do host: só a leitura que já achou a rota o cobre; em andamento ela pode voltar sem rota.
      if (!known && connectFound) return;
      forgetReach(s.id);
      connectChecked = true;
      const retry = () => {
        if (connectRetries >= CONNECT_ROUTE_RETRY_MS.length) return;
        connectRetry = setTimeout(() => {
          // O stream fechou: a conexão seguinte recebe o host de novo e lê por conta própria.
          if (!active()) return;
          forgetReach(s.id);
          refreshConnect(known, retry);
        }, CONNECT_ROUTE_RETRY_MS[connectRetries++]);
      };
      refreshConnect(known, retry);
    });
    // Revisões do trabalho da máquina: o mapa inteiro a cada troca. Repetido ou torto mantém o último.
    es.addEventListener('work_reviews', (e) => {
      if (!active()) return;
      answered();
      const data: string = e.data;
      if (workReviewsRaw.get(s.id) === data) return;
      const event = parseWorkReviewsEvent(data);
      if (!event) return;
      workReviewsRaw.set(s.id, data);
      setWorkReviewSummaries(s.id, event.reviews);
    });
    // Bancada de agentes: a rodada ativa e o último fim, a cada mudança. Repetido ou torto mantém o último.
    es.addEventListener('bench', (e) => {
      if (!active()) return;
      answered();
      const data: string = e.data;
      if (benchRaw.get(s.id) === data) return;
      const event = parseBenchEvent(data);
      if (!event) return;
      benchRaw.set(s.id, data);
      setBenchFeed(s.id, event);
    });
    // Assistente da máquina: cartões abertos e aviso de conversa nova.
    es.addEventListener('assistant', (e) => {
      if (!active()) return;
      answered();
      applyAssistantEvent(s.id, e.data);
    });
    es.onerror = (event) => {
      if (!active()) return;
      dropIntegrationApprovals();
      forgetBenchFeed(s.id);
      const status = (event as { xhrStatus?: number } | null)?.xhrStatus ?? 0;
      const http = Number.isInteger(status) && status >= 100 && status <= 599;
      lastFailureHttp.set(s.id, http);
      if (http) answered();
      else failed();
      streams.delete(s.id);
      es.close();
      if (http && rejected(status)) return;
      httpFailed();
      slots.set(s.id, failedSlot(s.id, http ? m.sessao_erro_servidor() : 'offline'));
      recomputeFromServer(set, s.id, true, attempt.generation);
      esquecerRota(s.id);
      scheduleRetry(s.id, get, set);
    };
    streams.set(s.id, es);
  } catch (error) {
    if (!isCurrent(attempt)) return;
    integrationApprovalsRaw.delete(s.id);
    if (s.id in get().integrationApprovals) {
      const { [s.id]: _dropped, ...integrationApprovals } = get().integrationApprovals;
      set({ integrationApprovals });
    }
    lastFailureHttp.set(s.id, false);
    registrarDiag({ evento: 'lista.falhou', nivel: 'erro', tela: 'lista', codigo: 'conexao',
      detalhe: error instanceof Error ? error.name : 'erro' }, s.baseUrl);
    failed();
    httpFailed();
    slots.set(s.id, failedSlot(s.id, 'offline'));
    recomputeFromServer(set, s.id, true, attempt.generation);
    esquecerRota(s.id);
    scheduleRetry(s.id, get, set);
  } finally {
    markWarmBatchServerDone(s.id, attempt.generation);
    if (connecting.get(s.id) === attempt) {
      connecting.delete(s.id);
      if (!isCurrent(attempt)) {
        // A decisão compartilhada de rota não aceita abort; só a geração atual pode usá-la.
        esquecerRota(s.id);
        if (foreground && refs > 0) connect(serversCache, get, set);
      }
    }
  }
}

function refresh(get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  const state = useServers.getState();
  const previous = serversCache;
  serversCache = state.servers.slice();
  if (initialKickPending && state.ready && foreground && refs > 0) {
    initialKickPending = false;
    for (const s of serversCache) if (respondeuRecentemente(s.id) && !isServerParked(s.id)) {
      retentarAgora(s.id);
      refused.delete(s.id);
    }
  }
  let droppedServer = false;
  for (const s of previous) {
    if (!hasServer(s)) {
      droppedServer = true;
      disconnect(s.id);
      esquecerServidor(s.id);
      failures.delete(s.id);
      connectRetried.delete(s.id);
      retryAt.delete(s.id);
      httpFailures.delete(s.id);
      httpRetryAt.delete(s.id);
      lastFailureHttp.delete(s.id);
      refused.delete(s.id);
      warmResumePending.delete(s.id);
      slots.delete(s.id);
      if (bootSnapshot) delete bootSnapshot.byServer[s.id];
      // Mesmo id com outro token ou endereço: o pedido antigo não é desta conexão.
      vaultRaw.delete(s.id);
      integrationApprovalsRaw.delete(s.id);
      whatsappOutboxRaw.delete(s.id);
      loginExpiringRaw.delete(s.id);
      connectHosts.delete(s.id);
      connectReads.delete(s.id);
      dropBenchFeed(s.id);
      const { [s.id]: _dropped, ...vault } = get().vault;
      const { [s.id]: _droppedApproval, ...integrationApprovals } = get().integrationApprovals;
      const { [s.id]: _droppedDrafts, ...whatsappOutbox } = get().whatsappOutbox;
      const { [s.id]: _droppedLogins, ...loginExpiring } = get().loginExpiring;
      set({ vault, integrationApprovals, whatsappOutbox, loginExpiring });
    } else if (serversCache.find((next) => next.id === s.id)?.inviteEnded) {
      disconnect(s.id);
      slots.delete(s.id);
    }
  }
  if (droppedServer) {
    cancelWarmBatch();
    if (bootSnapshot && Object.keys(bootSnapshot.byServer).length === 0) bootSnapshot = null;
    persistSnapshotNow();
  }
  if (activeId !== state.activeId) {
    activeId = state.activeId;
    if (activeId && !streams.has(activeId)) {
      clearTimeout(retryTimers.get(activeId));
      retryTimers.delete(activeId);
      retryAt.delete(activeId);
      if (isServerParked(activeId)) {
        httpFailures.delete(activeId);
        httpRetryAt.delete(activeId);
        retentarAgora(activeId);
      }
    }
  }
  connect(serversCache, get, set);
  scheduleParkedCheck(PARKED_CHECK_FIRST_MS, get, set);
  syncMachineEvents(get, set);
}

function start(get: () => SessionsState, set: (p: Partial<SessionsState>) => void) {
  storeGet = get;
  storeSet = set;
  unsubRecovered = onServerRecovered((id) => {
    refused.delete(id);
    failures.delete(id);
    retryAt.delete(id);
    if (machineLooksOff(id) && !lastFailureHttp.get(id)) {
      httpFailures.delete(id);
      httpRetryAt.delete(id);
    }
    clearTimeout(retryTimers.get(id));
    retryTimers.delete(id);
    if (!streams.has(id) && !connecting.has(id)) connect(serversCache, get, set, id);
  });
  unsubServers = useServers.subscribe((state, previousState) => {
    const same = state.servers.length === serversCache.length && state.servers.every((s, index) => {
      const old = serversCache[index];
      return s.id === old?.id && s.baseUrl === old.baseUrl && s.token === old.token && s.inviteEnded === old.inviteEnded;
    });
    if (same && state.activeId === activeId && state.ready === previousState.ready) {
      const learned = state.servers.some((s, index) => knownMachineId(s) !== knownMachineId(serversCache[index]));
      serversCache = state.servers.slice();
      // A filha de outra máquina acha o pai pelo id dela, que pode chegar depois da lista.
      if (learned) recompute(set);
      return;
    }
    refresh(get, set);
  });
  refresh(get, set);
}

function stop(set: (p: Partial<SessionsState>) => void) {
  unsubServers?.();
  unsubServers = null;
  unsubRecovered?.();
  unsubRecovered = null;
  pause();
  bootSnapshot = null;
  slots.clear();
  vaultRaw.clear();
  integrationApprovalsRaw.clear();
  whatsappOutboxRaw.clear();
  loginExpiringRaw.clear();
  workReviewsRaw.clear();
  benchRaw.clear();
  clearWorkReviewSummaries();
  clearBenchFeed();
  clearKeptRowSummaries();
  set({ vault: {}, integrationApprovals: {}, whatsappOutbox: {}, loginExpiring: {} });
  for (const [id, status] of refused) slots.set(id, { sessions: null, error: refusedError(status) });
  // hidden mantém? Não — limpa ao parar para próximo retain começar limpo
  hidden = new Map<string, string | null>();
  recompute(set);
}

export const useSessions = create<SessionsState>((set, get) => {
  const initial = initialBootState();
  return {
  rows: initial.rows,
  byServer: initial.byServer,
  byServerRecord: initial.byServerRecord,
  vault: {},
  integrationApprovals: {},
  whatsappOutbox: {},
  loginExpiring: {},
  tags: {},
  noticeIgnores: {},
  loading: initial.loading,
  servers: [],
  retain() {
    if (++refs === 1) start(get, set);
    // a volta serve de cleanup do useEffect
    return () => { if (refs > 0 && --refs === 0) stop(set); };
  },
  reconnect() {
    if (refs === 0 || !foreground) return;
    for (const s of serversCache) {
      if (connecting.has(s.id) || (streams.has(s.id) && !slots.get(s.id)?.error)) continue;
      disconnect(s.id);
      retentarAgora(s.id);
      retryAt.delete(s.id);
      httpFailures.delete(s.id);
      httpRetryAt.delete(s.id);
      refused.delete(s.id);
      connect(serversCache, get, set, s.id);
    }
  },
  setForeground(active) {
    if (active === foreground) return;
    foreground = active;
    if (!active) pause();
    else {
      if (refs > 0 && useServers.getState().ready) initialKickPending = false;
      for (const s of serversCache) {
        const wasRefused = refused.delete(s.id);
        const isActive = s.id === useServers.getState().activeId;
        // Parada com outra respondendo: quem a traz de volta é a pergunta à máquina ligada.
        if (!wasRefused && !isActive && isServerParked(s.id)) continue;
        httpRetryAt.delete(s.id);
        retentarAgora(s.id);
        retryAt.delete(s.id);
        if (listAnswering(s.id)) warmResumePending.add(s.id);
      }
      if (refs > 0 && serversCache.length > 0) holdDiagUploads();
      const batchGen = generation;
      const started = connect(serversCache, get, set);
      const enabledStarted = started.filter((s) => !s.disabled).map((s) => s.id);
      if (enabledStarted.length > 1) startWarmBatch(enabledStarted, set, batchGen);
      scheduleParkedCheck(PARKED_CHECK_FIRST_MS, get, set);
      syncMachineEvents(get, set);
    }
  },
  markDeleting(serverId: string, name: string) {
    cancelWarmBatch();
    hidden.set(`${serverId}::${name}`, jsonlDaSessao(slots, serverId, name));
    recompute(set);
  },
  unmarkDeleting(serverId: string, name: string) {
    cancelWarmBatch();
    hidden.delete(`${serverId}::${name}`);
    recompute(set);
  },
  };
});

/** Guarda a lista de avisos ignorados de um servidor; a mesma lista não troca o objeto. */
export function setNoticeIgnores(serverId: string, keys: string[]) {
  const all = useSessions.getState().noticeIgnores;
  if (all[serverId]?.join('\n') === keys.join('\n')) return;
  useSessions.setState({ noticeIgnores: { ...all, [serverId]: keys } });
}

/** Liga o armazenamento síncrono (MMKV) para o snapshot de boot e hidrata o Frame 0 antes do primeiro render. */
export function configureBootSnapshotStorage(storage: SnapshotStorage | null): void {
  snapshotStorage = storage;
  if (!storage || slots.size > 0 || refs > 0) return;
  bootSnapshot = loadBootSnapshot(storage);
  if (!bootSnapshot) return;
  const initial = initialBootState();
  useSessions.setState({
    rows: initial.rows,
    byServer: initial.byServer,
    byServerRecord: initial.byServerRecord,
    loading: initial.loading,
  });
}

// expõe reset apenas para testes (isso não vai para produção)
export function _resetSessionsForTests(options?: { reloadSnapshot?: boolean }) {
  if (snapshotSaveTimer !== undefined) {
    clearTimeout(snapshotSaveTimer);
    snapshotSaveTimer = undefined;
  }
  snapshotDirty = false;
  pause();
  connecting.clear();
  machineEventsRefused = null;
  clearTimeout(machineEventsTimer);
  machineEventsTimer = undefined;
  machineEventsFailures = 0;
  machineEventsLogged = false;
  connectRetried.clear();
  connectAccount = async () => null;
  foreground = true;
  retryTimers.clear();
  failures.clear();
  retryAt.clear();
  httpFailures.clear();
  httpRetryAt.clear();
  lastFailureHttp.clear();
  refused.clear();
  fullListOnly.clear();
  warmResumePending.clear();
  streams.clear();
  slots.clear();
  vaultRaw.clear();
  integrationApprovalsRaw.clear();
  whatsappOutboxRaw.clear();
  loginExpiringRaw.clear();
  workReviewsRaw.clear();
  benchRaw.clear();
  connectHosts.clear();
  connectReads.clear();
  clearWorkReviewSummaries();
  clearBenchFeed();
  clearKeptRowSummaries();
  hidden = new Map<string, string | null>();
  serversCache = [];
  if (options?.reloadSnapshot && snapshotStorage) {
    bootSnapshot = loadBootSnapshot(snapshotStorage);
  } else {
    bootSnapshot = null;
    if (snapshotStorage) clearBootSnapshot(snapshotStorage);
  }
  aggCache = { rows: [], byServer: [], loading: false };
  stableRows = new Map();
  pairSync.reset();
  pairSync = newPairSync();
  storeGet = null;
  storeSet = null;
  refs = 0;
  activeId = null;
  initialKickPending = true;
  appReadySettled = false;
  unsubServers?.();
  unsubServers = null;
  unsubRecovered?.();
  unsubRecovered = null;
  _limparEsfriamentoParaTestes();
  definirArmazem(null);
  configureCooldown();
  const initial = initialBootState();
  useSessions.setState({ rows: initial.rows, byServer: initial.byServer, byServerRecord: initial.byServerRecord, vault: {}, integrationApprovals: {}, whatsappOutbox: {}, loginExpiring: {}, tags: {}, noticeIgnores: {}, loading: initial.loading, servers: [] });
}
