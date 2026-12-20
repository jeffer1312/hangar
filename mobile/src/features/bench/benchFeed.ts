import { useSyncExternalStore } from 'react';
import type { BenchEvent } from '@hangar/core';

// O evento `bench` da lista ao vivo, por máquina, fora do store da lista: só a página da bancada o lê.
let all: Record<string, BenchEvent> = {};
const listeners = new Set<() => void>();
const notify = () => listeners.forEach((f) => f());
const subscribe = (f: () => void) => { listeners.add(f); return () => { listeners.delete(f); }; };

export function setBenchFeed(serverId: string, event: BenchEvent) {
  all = { ...all, [serverId]: event };
  notify();
}

export function clearBenchFeed() {
  if (Object.keys(all).length === 0) return;
  all = {};
  notify();
}

/** A bancada já tem uso no servidor; antes do primeiro evento, não. */
export function useBenchAvailable(serverId: string | null | undefined): boolean {
  return useSyncExternalStore(subscribe, () => (serverId ? all[serverId]?.available === true : false));
}

export function useBenchFeed(serverId: string | null | undefined): BenchEvent | null {
  return useSyncExternalStore(subscribe, () => (serverId ? all[serverId] ?? null : null));
}
