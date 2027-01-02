// Comando pesado em outra máquina: o que cada uma faz pelas outras (`/api/remote-runs/config`) e o que a tela mostra dela.
import { apiFetchForServer } from './api';
import type { Server } from './servers';
import * as m from './paraglide/messages';

export type HeavyRole = 'off' | 'help' | 'sandbox';
export const HEAVY_ROLES: readonly HeavyRole[] = ['off', 'help', 'sandbox'];
/** `from`: o identificador da máquina que pediu; `started_at` em segundos. */
export interface HeavyRun { id: string; command: string; from: string; started_at: number }
export interface HeavyMachine {
  role: HeavyRole;
  supported: boolean;
  os: string;
  packages_ready: boolean;
  packages_command: string;
  running: HeavyRun[];
  last_at: number | null;
  disk_free: number | null;
  disk_needed: number;
  cpu_pct: number | null;
  mem_total: number;
  mem_available: number;
}

/** Por que a máquina fica no fim da tela, sem a escolha. */
export type HeavyOut = 'mac' | 'windows' | 'offline' | 'outdated';
export type HeavyReading = { machine: HeavyMachine } | { out: HeavyOut };

const WAIT = 8000;
const GB = 1024 ** 3;

const reading = (raw: HeavyMachine): HeavyReading => {
  // A versão que já tinha a rota, mas não dizia o que está rodando.
  if (!Array.isArray(raw.running)) return { out: 'outdated' };
  if (!raw.supported) return { out: raw.os === 'macos' ? 'mac' : 'windows' };
  return { machine: raw };
};

/** Nunca falha: a máquina que não respondeu também aparece, com o motivo. */
export async function readHeavyMachine(server: Server): Promise<HeavyReading> {
  try {
    return reading(await apiFetchForServer<HeavyMachine>(server, '/api/remote-runs/config', undefined, WAIT));
  } catch (error) {
    return { out: (error as { status?: number }).status === 404 ? 'outdated' : 'offline' };
  }
}

/** Grava e devolve o que a máquina passou a dizer. */
export async function saveHeavyRole(server: Server, role: HeavyRole): Promise<HeavyReading> {
  return reading(await apiFetchForServer<HeavyMachine>(server, '/api/remote-runs/config', { method: 'PUT', body: JSON.stringify({ role }) }, WAIT));
}

export const heavyRoleName = (role: HeavyRole) =>
  ({ off: m.heavy_role_off, help: m.heavy_role_help, sandbox: m.heavy_role_sandbox })[role]();
export const heavyRoleText = (role: HeavyRole) =>
  ({ off: m.heavy_role_off_desc, help: m.heavy_role_help_desc, sandbox: m.heavy_role_sandbox_desc })[role]();
export const heavyOutText = (out: HeavyOut) =>
  ({ mac: m.heavy_not_linux_mac, windows: m.heavy_not_linux_windows, offline: m.heavy_offline, outdated: m.heavy_outdated })[out]();

/** A frase do topo. */
export function heavyHeadline(readings: readonly HeavyReading[]): string {
  const n = readings.reduce((sum, one) => sum + ('machine' in one ? one.machine.running.length : 0), 0);
  return n === 0 ? m.heavy_running_none() : n === 1 ? m.heavy_running_one() : m.heavy_running_many({ n });
}

/** Os GB livres, quando faltam para receber um comando; só importa para quem ajuda. */
export function heavyShortDisk(machine: HeavyMachine): { free: number; needed: number } | null {
  if (machine.role === 'off' || machine.disk_free === null || machine.disk_free >= machine.disk_needed) return null;
  return { free: Math.floor(machine.disk_free / GB), needed: Math.round(machine.disk_needed / GB) };
}

/** A linha embaixo do nome quando nada roda; `time` escreve a hora no fuso e no formato do aparelho. */
export function heavyIdleText(machine: HeavyMachine, time: (seconds: number) => string): string {
  if (heavyShortDisk(machine)) return m.heavy_no_room();
  return machine.last_at === null ? m.heavy_free() : m.heavy_free_last({ time: time(machine.last_at) });
}

/** `0:07`, `12:30`, `1:02:05`. Relógio adiantado da outra máquina não vira tempo negativo. */
export function heavyElapsed(startedAt: number, now: number): string {
  const all = Math.max(0, Math.floor(now - startedAt));
  const [hours, minutes, seconds] = [Math.floor(all / 3600), Math.floor(all / 60) % 60, all % 60];
  const two = (n: number) => String(n).padStart(2, '0');
  return hours ? `${hours}:${two(minutes)}:${two(seconds)}` : `${minutes}:${two(seconds)}`;
}

/** Uso de memória em %, ou `null` sem medida. */
export const heavyMemoryPct = (machine: HeavyMachine): number | null =>
  machine.mem_total > 0 ? Math.round(100 * (1 - machine.mem_available / machine.mem_total)) : null;
