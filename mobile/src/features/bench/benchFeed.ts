import { useSyncExternalStore } from 'react';
import type { BenchEvent } from '@hangar/core';

// O evento `bench` da lista ao vivo, por máquina, fora do store da lista: só a página da bancada o lê.
let all: Record<string, BenchEvent> = {};
// Máquinas cujo stream caiu: o evento guardado pode ser mais velho que a leitura HTTP, que passa a valer para a rodada.
let stale = new Set<string>();
const listeners = new Set<() => void>();
const notify = () => listeners.forEach((f) => f());
const subscribe = (f: () => void) => { listeners.add(f); return () => { listeners.delete(f); }; };

export function setBenchFeed(serverId: string, event: BenchEvent) {
  all = { ...all, [serverId]: event };
  if (stale.has(serverId)) { stale = new Set(stale); stale.delete(serverId); }
  notify();
}

/** O stream da máquina caiu: o andamento sai do evento até chegar o da conexão nova; a disponibilidade fica. */
export function staleBenchFeed(serverId: string) {
  if (!(serverId in all) || stale.has(serverId)) return;
  stale = new Set(stale).add(serverId);
  notify();
}

/** Mesmo id com outro endereço ou token: o que veio da conexão antiga não vale mais. */
export function dropBenchFeed(serverId: string) {
  if (!(serverId in all)) return;
  const { [serverId]: _dropped, ...rest } = all;
  all = rest;
  if (stale.has(serverId)) { stale = new Set(stale); stale.delete(serverId); }
  notify();
}

export function clearBenchFeed() {
  if (Object.keys(all).length === 0) return;
  all = {};
  stale = new Set();
  notify();
}

/** A bancada já tem uso no servidor; antes do primeiro evento, não. */
export function useBenchAvailable(serverId: string | null | undefined): boolean {
  return useSyncExternalStore(subscribe, () => (serverId ? all[serverId]?.available === true : false));
}

/** O stream da máquina caiu com um evento guardado: a tela relê pela HTTP, que passa a valer. */
export function useBenchFeedStale(serverId: string | null | undefined): boolean {
  return useSyncExternalStore(subscribe, () => (serverId ? stale.has(serverId) : false));
}

export function useBenchFeed(serverId: string | null | undefined): BenchEvent | null {
  return useSyncExternalStore(subscribe, () => (serverId && !stale.has(serverId) ? all[serverId] ?? null : null));
}
