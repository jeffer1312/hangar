// Retrato da tela Status: espelho de `crates/hangar-api/src/status.rs`. Campo com `?` é bloco ou
// valor sem fonte no servidor (a tela esconde ou mostra "—", nunca um zero inventado).
import { apiFetchForServer, ensureConfirmedRoute } from './api';
import { apiEnv, type EventSourceLike } from './apiEnv';
import { novoReq, registrar as registrarDiag } from './diag';
import { intlLocale } from './i18n';
import * as m from './paraglide/messages';
import { baseOf } from './rota';
import type { Server } from './servers';

export interface StatusPoint { ts: string; v: number }

export interface StatusServerBlock {
  version: string;
  commit?: string;
  pid: number;
  started_at: string;
  rss_bytes: number;
  /** Só existe a partir da segunda amostra. */
  cpu_pct?: number;
  rss_series: StatusPoint[];
  cpu_series: StatusPoint[];
  rss_avg_bytes?: number;
  cpu_avg_pct?: number;
}

export type StatusExitKind = 'crash' | 'update' | 'requested';

export interface StatusExit {
  ts: string;
  kind: StatusExitKind;
  /** Código; o texto sai de `status_exit_cause_<cause>`. */
  cause?: string;
  from?: string;
  to?: string;
  error_lines: string[];
}

export interface StatusExitsBlock { items: StatusExit[] }

export interface StatusUpdateResult {
  ts: string;
  ok: boolean;
  step?: string;
}

export interface StatusUpdateBlock {
  channel: string;
  installed: string;
  available?: string;
  last_check?: string;
  last_result?: StatusUpdateResult;
}

export type StatusMachineState = 'ok' | 'down' | 'unknown';

export interface StatusAppReport {
  version: string;
  rss_bytes: number;
  cpu_pct: number;
  platform: string;
  host: string;
}

export interface StatusMachine {
  id: string;
  label: string;
  this_machine: boolean;
  state: StatusMachineState;
  down_since?: string;
  latency_ms?: number;
  server_version?: string;
  outdated: boolean;
  lan: boolean;
  app?: StatusAppReport;
}

export interface StatusUsage {
  key: string;
  count: number;
  rss_bytes?: number;
  cpu_pct?: number;
}

export interface StatusDeadSession { name: string; cause: string }

/** Consumo de uma sessão; CPU em porcentagem de um núcleo. */
export interface StatusSessionUse {
  name: string;
  provider: string;
  headless: boolean;
  asleep: boolean;
  /** O mesmo da linha da lista (`working`, `idle`, `awaiting_input`, …). */
  state: string;
  rss_bytes?: number;
  cpu_pct?: number;
  /** Criação original da sessão; ausente sem spec. */
  created_at?: string;
  /** Até 20 pontos (5 min), mais antigo primeiro. */
  cpu_series: number[];
}

export interface StatusSessionsBlock {
  open: number;
  by_provider: StatusUsage[];
  by_process: StatusUsage[];
  dead: StatusDeadSession[];
  asleep: number;
  queued: number;
  oldest_queued_secs?: number;
  /** Ausente = servidor antigo; vazia = nenhuma sessão. */
  items?: StatusSessionUse[];
}

export interface StatusHourBucket { hour_start: string; slow: number; errors: number }

export interface StatusRouteStat {
  route: string;
  count: number;
  worst_ms?: number;
  last_code: number;
}

export type StatusWatchdogKind = 'late' | 'withheld';

export interface StatusWatchdogEvent {
  ts: string;
  kind: StatusWatchdogKind;
  ms?: number;
}

export interface StatusSlowBlock {
  hours: StatusHourBucket[];
  top_routes: StatusRouteStat[];
  watchdog: StatusWatchdogEvent[];
}

export interface StatusDiskUse { used: number; total: number }

/** `bytes` é o último valor conhecido; `computing` diz que há uma conta em andamento. */
export interface StatusDirSize { bytes?: number; computing: boolean }

export interface StatusHostBlock {
  mem_total: number;
  mem_available: number;
  swap_total: number;
  swap_used: number;
  /** Ausente no Windows. */
  load?: [number, number, number];
  cpus: number;
  disk_home: StatusDiskUse;
  disk_tmp?: StatusDiskUse;
  dir_hangar: StatusDirSize;
  dir_build_cache: StatusDirSize;
  /** Máquina inteira, 0–100; ausente na primeira leitura. */
  cpu_pct?: number;
}

/** Uma faixa; CPU em porcentagem da máquina. */
export interface StatusShare { rss_bytes: number; cpu_pct?: number }

/**
 * Parte do Hangar (`server`, `app`, `cano`, `tmux`, `helpers`: o que o Hangar abriu fora das sessões);
 * CPU em porcentagem de um núcleo. Na versão leve, `cpu_series` vem vazia.
 */
export interface StatusPart {
  key: string;
  count: number;
  rss_bytes?: number;
  cpu_pct?: number;
  cpu_series: number[];
}

export interface StatusNamedUse { name: string; rss_bytes: number }

/** CPU de cada faixa numa rodada, em porcentagem da máquina. */
export interface StatusBandPoint { ts: string; hangar: number; agents: number; rest: number }

export interface StatusPcBlock {
  hangar: StatusShare;
  agents: StatusShare;
  rest: StatusShare;
  hangar_parts: StatusPart[];
  /** Até 3 programas de fora do Hangar, somados por executável. */
  rest_top: StatusNamedUse[];
  /** Até 240 pontos (1 h), mais antigo primeiro; vazia na versão leve. */
  cpu_history: StatusBandPoint[];
}

/** `enabled`: supervisão ligada pela pessoa; `running`: os dois filhos de pé; `error`: último erro, só com a máquina ligada. */
export interface StatusConnectState { enabled: boolean; running: boolean; error?: string; stage?: StatusConnectStage }

/**
 * Passo da ligação (contrato C3); `done_bytes`/`total_bytes` só no download, `code` e `at` (último passo atingido) só em `failed`.
 * `step` fica `string`: servidor mais novo pode mandar passo que este cliente não conhece.
 */
export interface StatusConnectStage { step: string; done_bytes?: number; total_bytes?: number; code?: string; at?: string }

/** `working`: a linha "Ligando: <passo>…" e, no download com total, a barra; `failed`: o erro e onde parou. */
export type ConnectStageView =
  | { kind: 'working'; text: string; progress?: { fraction: number; text: string } }
  | { kind: 'failed'; text: string; at?: string }
  | { kind: 'ready' };

const CONNECT_STEP_TEXT: Record<string, () => string> = {
  signing_in: m.connect_step_signing_in,
  registering: m.connect_step_registering,
  downloading_caddy: m.connect_step_downloading_caddy,
  tunnel_login: m.connect_step_tunnel_login,
  starting_site: m.connect_step_starting_site,
  certificate: m.connect_step_certificate,
  checking_outside: m.connect_step_checking_outside,
};

const CONNECT_FAILURES: Record<string, () => string> = {
  connect_download_failed: m.connect_failed_download,
  connect_binary_hash: m.connect_failed_binary,
  connect_binary_missing: m.connect_failed_binary,
  connect_binary_write_failed: m.connect_failed_write,
  connect_private_failed: m.connect_failed_write,
  connect_path_invalid: m.connect_failed_write,
  connect_platform_unsupported: m.connect_failed_platform,
  connect_program_blocked: m.connect_failed_program_blocked,
  connect_program_missing: m.connect_failed_program_missing,
  connect_start_failed: m.connect_failed_start,
  connect_leftover_alive: m.connect_failed_start,
  connect_child_failed: m.connect_failed_start,
  connect_child_down: m.connect_failed_start,
  connect_taskkill_missing: m.connect_failed_start,
  connect_state_unreadable: m.connect_failed_start,
  connect_service_invalid: m.connect_failed_start,
  connect_port_is_main: m.connect_failed_port,
  connect_port_busy: m.connect_failed_port,
  connect_tunnel_login_refused: m.connect_failed_tunnel_login,
  connect_tunnel_proxy_refused: m.connect_failed_tunnel_proxy,
  connect_tunnel_down: m.connect_failed_tunnel_down,
  connect_certificate_timeout: m.connect_failed_certificate,
  connect_outside_unreachable: m.connect_failed_outside,
};

const MIB = 1024 * 1024;

// O formatador custa caro para montar a cada leitura: um por idioma.
let mbFormatCache: { locale: string; format: Intl.NumberFormat } | null = null;
function mbFormat(): Intl.NumberFormat {
  const locale = intlLocale();
  if (mbFormatCache?.locale !== locale) {
    mbFormatCache = { locale, format: new Intl.NumberFormat(locale, { minimumFractionDigits: 1, maximumFractionDigits: 1 }) };
  }
  return mbFormatCache.format;
}

// O nome vem do servidor: `constructor` ou `toString` achariam a função herdada do Object.
const own = <T>(table: Record<string, T>, key: string | undefined): T | undefined =>
  key !== undefined && Object.prototype.hasOwnProperty.call(table, key) ? table[key] : undefined;

/** A frase de um código da ligação que parou; `undefined` para o que este cliente não conhece. */
export const connectFailureText = (code: string): string | undefined => own(CONNECT_FAILURES, code)?.();

/** O que a tela diz do passo da ligação, já no idioma do aparelho. */
export function connectStageView(stage: StatusConnectStage): ConnectStageView {
  if (stage.step === 'ready') return { kind: 'ready' };
  if (stage.step === 'failed') {
    const text = own(CONNECT_FAILURES, stage.code)?.() ?? m.connect_failed_generic();
    // Servidor antigo não manda `at`, e passo que este cliente não conhece não tem nome: fica só o erro.
    const at = own(CONNECT_STEP_TEXT, stage.at);
    return at ? { kind: 'failed', text, at: m.connect_failed_at({ step: at() }) } : { kind: 'failed', text };
  }
  const name = own(CONNECT_STEP_TEXT, stage.step);
  if (!name) return { kind: 'working', text: m.native_connect_turning_on() };
  const text = m.connect_step_now({ step: name() });
  const { done_bytes: done, total_bytes: total } = stage;
  if (stage.step !== 'downloading_caddy' || done === undefined || !total) return { kind: 'working', text };
  const mb = mbFormat();
  return {
    kind: 'working', text,
    progress: { fraction: Math.min(done / total, 1), text: m.connect_download_progress({ done: mb.format(done / MIB), total: mb.format(total / MIB) }) },
  };
}

export interface StatusOutsideBlock {
  connect?: StatusConnectState;
  funnel?: boolean;
  keyring_locked?: boolean;
}

export interface StatusLeftoversBlock {
  tmux_orphans?: string[];
  cano_orphans?: number;
}

export type StatusSeverity = 'bad' | 'warn';
export type StatusAttentionTarget = 'server' | 'exits' | 'machines' | 'sessions' | 'slow' | 'host' | 'outside';

/** O texto sai de `status_attention_<code>` com `args`, no idioma do aparelho. */
export interface StatusAttention {
  severity: StatusSeverity;
  code: string;
  target: StatusAttentionTarget;
  args: string[];
}

export interface StatusSnapshot {
  generated_at: string;
  server?: StatusServerBlock;
  exits?: StatusExitsBlock;
  update?: StatusUpdateBlock;
  machines?: StatusMachine[];
  sessions?: StatusSessionsBlock;
  slow?: StatusSlowBlock;
  host?: StatusHostBlock;
  outside?: StatusOutsideBlock;
  leftovers?: StatusLeftoversBlock;
  pc?: StatusPcBlock;
  attention: StatusAttention[];
}

/** Memória usada ou CPU da máquina a partir daqui acende o brilho amarelo. */
export const HEALTH_WARN_PCT = 85;

export type StatusGlow = 'ok' | 'warn' | 'bad';

export interface StatusHealth { bad: number; warn: number; glow: StatusGlow }

/** Problema sério que acontece agora: a queda do servidor que já passou (`exits_crash`) é aviso. */
export const isCurrentProblem = (a: StatusAttention) => a.severity === 'bad' && a.code !== 'exits_crash';

/**
 * Resumo do ícone: `bad` conta só problema sério que acontece agora. A queda do servidor que já
 * passou (`exits_crash`) nunca acende o número e conta como aviso. O nativo tem a mesma regra em Rust,
 * presa aos mesmos casos (`statusHealth.fixtures.json`).
 */
export function healthOf(snapshot: StatusSnapshot): StatusHealth {
  const bad = snapshot.attention.filter(isCurrentProblem).length;
  const warn = snapshot.attention.length - bad;
  const host = snapshot.host;
  const memory = host && host.mem_total > 0 ? ((host.mem_total - host.mem_available) * 100) / host.mem_total : 0;
  const hot = memory >= HEALTH_WARN_PCT || (host?.cpu_pct ?? 0) >= HEALTH_WARN_PCT;
  return { bad, warn, glow: bad > 0 ? 'bad' : hot ? 'warn' : 'ok' };
}

/**
 * Frações das três faixas (Hangar, Agentes, Resto) num anel ou barra, a mesma conta do `fit` do nativo: valor não
 * finito ou negativo vira 0; passou de uma volta, encolhem na proporção; as bordas acumuladas andam em passos de
 * 0,5 %, para o ruído não reanimar o anel e a soma nunca passar de 1.
 */
export function fitBands(parts: readonly number[]): number[] {
  const clean = parts.map((p) => (Number.isFinite(p) ? Math.max(p, 0) : 0));
  const sum = clean.reduce((a, b) => a + b, 0);
  const k = sum > 1 ? 1 / sum : 1;
  let end = 0;
  let edge = 0;
  return clean.map((p) => {
    end += p * k;
    const next = Math.round(end * 200) / 200;
    const share = next - edge;
    edge = next;
    return share;
  });
}

/**
 * Frações da máquina (0–1) por faixa, na ordem Hangar, Agentes, Resto: `mem` sobre a memória total e `cpu` sobre a
 * CPU inteira, já passadas por `fitBands`. Servidor sem faixas: o uso todo entra em Resto. Sem a máquina, `null`.
 */
export function statusBands(snap: Pick<StatusSnapshot, 'host' | 'pc'>): { mem: number[]; cpu: number[] } | null {
  const host = snap.host;
  if (!host || host.mem_total <= 0) return null;
  const total = host.mem_total;
  const pc = snap.pc;
  if (pc) {
    const shares = [pc.hangar, pc.agents, pc.rest];
    return { mem: fitBands(shares.map((s) => s.rss_bytes / total)), cpu: fitBands(shares.map((s) => (s.cpu_pct ?? 0) / 100)) };
  }
  return { mem: fitBands([0, 0, (total - host.mem_available) / total]), cpu: fitBands([0, 0, (host.cpu_pct ?? 0) / 100]) };
}

/** Falha de uma leitura do retrato: `code` é o HTTP e `reason`, o `code` do erro (ex.: `server_identity_unconfirmed`), quando vêm. */
export type StatusFailure = { code?: number; reason?: string; detail: string };

/** Retrato de outra máquina sem leitura boa há mais que isto deixa de valer: anéis vazios e fora do número do ícone. */
export const PEER_STALE_MS = 90_000;

/** O último retrato bom de outra máquina (`at`, a hora dele) e a falha da última leitura, se falhou. */
export type PeerState = { snap?: StatusSnapshot; at?: number; failure?: StatusFailure };

export const peerSnap = (p: PeerState | undefined, now: number): StatusSnapshot | undefined =>
  p?.snap && now - (p.at ?? 0) <= PEER_STALE_MS ? p.snap : undefined;

/** As máquinas do retrato local sem os aparelhos (`app:`); com uma só, nada: a tela fica como sem a lista. */
export function railMachines(snap: StatusSnapshot | undefined): StatusMachine[] | null {
  const list = (snap?.machines ?? []).filter((mc) => !mc.id.startsWith('app:'));
  return list.length >= 2 ? list : null;
}

/** Outras máquinas que o bloco local diz estarem de pé: só elas são lidas. */
export const peerIds = (machines: StatusMachine[] | undefined): string[] =>
  (machines ?? []).filter((mc) => !mc.id.startsWith('app:') && !mc.this_machine && mc.state === 'ok').map((mc) => mc.id);

/** Nome do evento do SSE que carrega cada retrato. */
export const STATUS_EVENT = 'status';

/**
 * `light`: retrato sem `pc.cpu_history` nem a série de cada parte do Hangar (as das sessões ficam). O
 * cliente pede leve com a tela de Status fechada e completo com ela aberta. `icon`, só junto de `light`: apenas o
 * que o ícone fechado lê, sem repetir a cada leitura o que não mudou; servidor antigo o ignora e manda o leve.
 */
export interface StatusRequestOptions { light?: boolean; icon?: boolean; timeoutMs?: number }

export function getStatus(s: Server, opts: StatusRequestOptions = {}): Promise<StatusSnapshot> {
  return apiFetchForServer<StatusSnapshot>(s, opts.light ? `/api/status?light=1${opts.icon ? '&icon=1' : ''}` : '/api/status', undefined, opts.timeoutMs);
}

/**
 * Retrato de outra máquina do `peers.json` de `s`, pedido por ele (`Machine.id` do bloco `machines`). 404: a
 * máquina saiu do `peers.json`; 502: fora do ar, recusou ou sem a tela de Status. O prazo é maior que o normal: o
 * servidor espera até 25 s pelo primeiro retrato da outra máquina.
 */
export function getPeerStatus(s: Server, id: string, opts: Pick<StatusRequestOptions, 'light'> = {}): Promise<StatusSnapshot> {
  const path = `/api/status/peer/${encodeURIComponent(id)}`;
  return apiFetchForServer<StatusSnapshot>(s, opts.light ? `${path}?light=1` : path, undefined, PEER_STATUS_TIMEOUT_MS);
}

const PEER_STATUS_TIMEOUT_MS = 35_000;

/** Dado de um evento `status`; `null` quando não é um retrato (JSON torto ou sem os campos da raiz). */
export function parseStatusEvent(data: string): StatusSnapshot | null {
  let raw: unknown;
  try { raw = JSON.parse(data); } catch { return rejectStatusEvent('json_invalido'); }
  if (!raw || typeof raw !== 'object') return rejectStatusEvent('nao_objeto');
  const snap = raw as Partial<StatusSnapshot>;
  if (typeof snap.generated_at !== 'string' || !Array.isArray(snap.attention)) return rejectStatusEvent('sem_campos_raiz');
  return snap as StatusSnapshot;
}

// O SSE manda um retrato a cada poucos segundos: um quadro torto se repete, e o diário leva um por tipo.
const rejectedStatusEvents = new Set<string>();
function rejectStatusEvent(codigo: string): null {
  if (!rejectedStatusEvents.has(codigo)) {
    rejectedStatusEvents.add(codigo);
    registrarDiag({ evento: 'status.evento_invalido', nivel: 'aviso', codigo });
  }
  return null;
}

// só para testes
export function _resetStatusEventRejectsForTests(): void { rejectedStatusEvents.clear(); }

// Mesma convenção de `openSessionsStream`: ?token só fora da origem (EventSource não manda
// cabeçalho e cross-origin não leva cookie), cookie na mesma origem.
export function openStatusStream(s: Server, req = novoReq(), opts: StatusRequestOptions = {}): EventSourceLike {
  const o = apiEnv().origin;
  const base = baseOf(s);
  ensureConfirmedRoute(base);
  const isSameOrigin = !!o && (!base || base === o);
  const params = new URLSearchParams();
  if (!isSameOrigin) params.set('token', s.token);
  if (req) params.set('diag_req', req);
  if (opts.light) params.set('light', '1');
  if (opts.light && opts.icon) params.set('icon', '1');
  const qs = params.toString();
  return apiEnv().createEventSource(`${base}/api/status/events${qs ? `?${qs}` : ''}`, { withCredentials: isSameOrigin });
}
