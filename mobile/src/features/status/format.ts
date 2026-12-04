import { intlLocale, type StatusAttention, type StatusHealth, type StatusExit, type StatusPart, type StatusSessionUse, type StatusSnapshot, type StatusUpdateBlock } from '@hangar/core';
import * as m from '../../paraglide/messages';

const MIB = 1024 * 1024;
const GIB = MIB * 1024;

export const num = (value: number, digits = 0) => value.toLocaleString(intlLocale(), { maximumFractionDigits: digits, minimumFractionDigits: digits });

/** Memória e disco: GB com uma casa a partir de 1 GB, MB inteiro abaixo. */
export function bytes(n: number | undefined): string {
  if (n === undefined || !Number.isFinite(n)) return '—';
  return n >= GIB ? `${num(n / GIB, 1)} GB` : `${num(n / MIB)} MB`;
}

export const pct = (value: number | undefined) => value === undefined ? '—' : `${num(value, 1)} %`;

/** O estado do resumo em uma frase: problemas sérios, PC sobrecarregado ou tudo certo. */
export const healthTitle = (h: StatusHealth) => h.bad === 1 ? m.status_pop_bad_one() : h.bad > 1 ? m.status_pop_bad({ count: String(h.bad) })
  : h.glow === 'warn' ? m.status_pop_hot() : m.status_health_ok();

/** Tempo decorrido em minutos, horas ou dias com horas ("3 d 4 h"). */
export function duration(ms: number): string {
  const minutes = Math.max(0, Math.floor(ms / 60_000));
  if (minutes < 60) return m.status_duration_minutes({ n: String(minutes) });
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return m.status_duration_hours({ n: String(hours) });
  return m.status_duration_days({ d: String(Math.floor(hours / 24)), h: String(hours % 24) });
}

export const since = (iso: string | undefined, now = Date.now()) => {
  const t = iso ? Date.parse(iso) : NaN;
  return Number.isFinite(t) ? duration(now - t) : '—';
};

/** Texto de um ponto de atenção; o código vem do servidor e só os conhecidos viram frase. */
export function attentionText(a: StatusAttention, now = Date.now()): string {
  const [a0 = '', a1 = '', a2 = ''] = a.args;
  switch (a.code) {
    case 'machine_down': return m.status_attention_machine_down({ name: a0, since: since(a1, now) });
    case 'exits_crash': return m.status_attention_exits_crash({ count: a0 });
    case 'machine_outdated': return m.status_attention_machine_outdated({ name: a0, version: a1 });
    case 'app_version_differs': return m.status_attention_app_version_differs({ host: a0, version: a1, server: a2 });
    case 'disk_full': return m.status_attention_disk_full({ pct: a0 });
    case 'tmp_full': return m.status_attention_tmp_full({ pct: a0 });
    case 'session_dead': return m.status_attention_session_dead({ name: a0 });
    case 'queue_stuck': return m.status_attention_queue_stuck({ minutes: a0 });
    case 'server_errors': return m.status_attention_server_errors({ count: a0 });
    case 'watchdog': return m.status_attention_watchdog({ count: a0 });
    case 'keyring_locked': return m.status_attention_keyring_locked();
    // O tamanho vem em bytes; sem programa de fora a frase é outra.
    case 'host_memory_full': return a1
      ? m.status_attention_host_memory_full({ pct: a0, name: a1, size: bytes(Number(a2)) })
      : m.status_attention_host_memory_full_no_top({ pct: a0 });
    default: return [a.code, ...a.args].join(' · ');
  }
}

export function exitKindText(kind: StatusExit['kind']): string {
  return kind === 'crash' ? m.status_exit_crash() : kind === 'update' ? m.status_exit_update() : m.status_exit_requested();
}

/** Linha de baixo de uma saída: causa da queda ou as versões da atualização. */
export function exitDetail(e: StatusExit): string {
  if (e.from || e.to) return m.status_exit_versions({ from: e.from ?? '—', to: e.to ?? '—' });
  if (!e.cause) return '';
  switch (e.cause) {
    case 'out_of_memory': return m.status_exit_cause_out_of_memory();
    case 'exit_code': return m.status_exit_cause_exit_code();
    case 'signal': return m.status_exit_cause_signal();
    case 'core_dump': return m.status_exit_cause_core_dump();
    case 'watchdog': return m.status_exit_cause_watchdog();
    case 'timeout': return m.status_exit_cause_timeout();
    default: return m.status_exit_cause_other({ code: e.cause });
  }
}

export const when = (iso: string) => new Date(iso).toLocaleString(intlLocale(), { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });

export function updateLines(u: StatusUpdateBlock, now = Date.now()): { title: string; detail: string } {
  const title = u.available ? m.status_update_available({ version: u.available }) : m.status_update_latest();
  const channel = u.channel === 'stable' ? m.status_update_channel_stable() : u.channel === 'beta' ? m.status_update_channel_beta() : m.status_update_channel_other({ name: u.channel });
  const parts = [channel];
  if (u.last_check) parts.push(m.status_update_checked({ time: since(u.last_check, now) }));
  if (u.last_result) parts.push(u.last_result.ok ? m.status_update_last_ok() : u.last_result.step ? m.status_update_last_failed_step({ step: u.last_result.step }) : m.status_update_last_failed());
  return { title, detail: parts.join(' · ') };
}

export function processName(key: string): string {
  switch (key) {
    case 'claude': return m.status_process_claude();
    case 'codex_app_server': return m.status_process_codex_app_server();
    // O agy entra no mesmo grupo de processo do Pi, do omp e do Kimi.
    case 'pi_omp_kimi': return m.mobile_status_process_pi_omp_kimi_agy();
    case 'cano': return m.status_process_cano();
    case 'tmux': return m.status_process_tmux();
    default: return key;
  }
}

export function platformName(platform: string): string {
  switch (platform) {
    case 'linux': return 'Linux';
    case 'windows': return 'Windows';
    case 'macos': return 'macOS';
    default: return platform;
  }
}

export type Band = 'hangar' | 'agents' | 'rest';
export const BANDS: Band[] = ['hangar', 'agents', 'rest'];

export function bandName(band: Band): string {
  return band === 'hangar' ? m.status_band_hangar() : band === 'agents' ? m.status_band_agents() : m.status_band_rest();
}

/**
 * Frações da máquina (0–1) por faixa, na ordem Hangar, Agentes, Resto: `mem` sobre a memória total e
 * `cpu` sobre a CPU inteira. Servidor sem faixas: o uso todo entra em Resto. Sem a máquina, `null`.
 */
export function bandsOf(snap: Pick<StatusSnapshot, 'host' | 'pc'>): { mem: number[]; cpu: number[] } | null {
  const host = snap.host;
  if (!host || host.mem_total <= 0) return null;
  const total = host.mem_total;
  const pc = snap.pc;
  if (pc) {
    const shares = [pc.hangar, pc.agents, pc.rest];
    return { mem: shares.map((s) => s.rss_bytes / total), cpu: shares.map((s) => (s.cpu_pct ?? 0) / 100) };
  }
  return { mem: [0, 0, (total - host.mem_available) / total], cpu: [0, 0, (host.cpu_pct ?? 0) / 100] };
}

export type SessionSort = 'cpu' | 'memory' | 'age';
export type SessionFilter = 'all' | 'terminal' | 'headless';

const HOT_CPU = 50;
const HOT_RSS = 1024 * 1024 * 1024;
/** Faixa amarela da linha: CPU acima de meio núcleo ou memória acima de 1 GiB. */
export const isHot = (s: StatusSessionUse) => (s.cpu_pct ?? 0) > HOT_CPU || (s.rss_bytes ?? 0) > HOT_RSS;

/** Linhas da tabela filtradas e ordenadas; valor ausente (dormindo, sem spec) vai para o fim. */
export function sessionRows(items: StatusSessionUse[], sort: SessionSort, filter: SessionFilter): StatusSessionUse[] {
  const shown = items.filter((s) => filter === 'all' || (filter === 'headless') === s.headless);
  const key = (s: StatusSessionUse): number | undefined => {
    if (sort === 'cpu') return s.cpu_pct;
    if (sort === 'memory') return s.rss_bytes;
    const t = s.created_at ? Date.parse(s.created_at) : NaN;
    return Number.isFinite(t) ? -t : undefined;
  };
  return shown.map((s) => ({ s, k: key(s) })).sort((p, q) => {
    if (p.k === undefined || q.k === undefined) return p.k === undefined ? (q.k === undefined ? 0 : 1) : -1;
    return q.k - p.k;
  }).map(({ s }) => s);
}

/** As que mais gastam CPU agora, para o painel do ícone. */
export const topSessions = (items: StatusSessionUse[] | undefined, n = 3) =>
  sessionRows((items ?? []).filter((s) => !s.asleep && s.cpu_pct !== undefined), 'cpu', 'all').slice(0, n);

export function stateText(s: StatusSessionUse): string {
  if (s.asleep) return m.status_state_asleep();
  switch (s.state) {
    case 'working': return m.status_state_working();
    case 'awaiting_input': return m.status_state_awaiting();
    case 'idle': return m.status_state_idle();
    default: return s.state;
  }
}

export function partName(p: StatusPart): { name: string; sub: string } {
  switch (p.key) {
    case 'server': return { name: m.status_part_server(), sub: 'hangar-server' };
    case 'app': return { name: m.status_part_app(), sub: m.status_part_app_sub() };
    case 'cano': return { name: m.status_part_cano(), sub: m.status_part_cano_sub({ count: String(p.count) }) };
    case 'tmux': return { name: m.status_part_tmux(), sub: m.status_part_tmux_sub() };
    case 'helpers': return { name: m.status_part_helpers(), sub: m.status_part_helpers_sub() };
    default: return { name: p.key, sub: '' };
  }
}

export interface MemoryCell { label: string; bytes: number }
export interface MemoryGroup { band: Band; bytes: number; cells: MemoryCell[] }

/**
 * Treemap da memória em três grupos: as partes do Hangar, as três sessões que mais gastam com o resto
 * somado e os programas de fora com "outros". A sobra que não cabe no detalhe vira a última célula.
 */
export function memoryGroups(snap: StatusSnapshot): MemoryGroup[] | null {
  const pc = snap.pc;
  if (!pc) return null;
  const rest = (total: number, cells: MemoryCell[], label: string) => {
    const left = total - cells.reduce((s, c) => s + c.bytes, 0);
    return left > total * 0.02 ? [...cells, { label, bytes: left }] : cells;
  };
  const parts = pc.hangar_parts.filter((p) => (p.rss_bytes ?? 0) > 0).sort((p, q) => (q.rss_bytes ?? 0) - (p.rss_bytes ?? 0))
    .map((p) => ({ label: partName(p).name, bytes: p.rss_bytes ?? 0 }));
  const sessions = sessionRows((snap.sessions?.items ?? []).filter((s) => (s.rss_bytes ?? 0) > 0), 'memory', 'all');
  const top = sessions.slice(0, 3).map((s) => ({ label: s.name, bytes: s.rss_bytes ?? 0 }));
  const more = sessions.length - top.length;
  const agents = more > 0 ? rest(pc.agents.rss_bytes, top, m.status_memory_more({ count: String(more) })) : top;
  const outside = rest(pc.rest.rss_bytes, pc.rest_top.map((n) => ({ label: n.name, bytes: n.rss_bytes })), m.status_memory_others());
  return [
    { band: 'hangar', bytes: pc.hangar.rss_bytes, cells: parts },
    { band: 'agents', bytes: pc.agents.rss_bytes, cells: agents },
    { band: 'rest', bytes: pc.rest.rss_bytes, cells: outside },
  ];
}
