import * as m from './paraglide/messages';
import type { MemoryNote } from './privateMemory';

type Peer = {peer: string; local_card: string};
export type SyncCommand =
  | {op: 'status'}
  | {op: 'host'; enabled: boolean}
  | ({op: 'retry'} & Peer)
  | ({op: 'relay'; relay: string | null} & Peer);

export interface MemoryLink {
  peer: string;
  card: string;
  approved: boolean;
  blocked?: "capture" | "peer" | null;
  relay: string | null;
  confirmed: number;
  pending: number;
  deposited: number;
  received: number;
  problem: string | null;
  /** Notas daqui que a outra máquina recusou; ausente em servidor antigo. */
  refused?: number;
}

export interface MemorySync {
  machine: string;
  peers: string[];
  notes: number;
  head: number;
  hosting: boolean;
  links: MemoryLink[];
}

/** "1 nota não entrou na outra máquina"; `null` sem nenhuma ou em servidor antigo. */
export function syncLeftOut({ refused }: Pick<MemoryLink, 'refused'>): string | null {
  if (!refused) return null;
  return refused === 1 ? m.memory_sync_left_out_one() : m.memory_sync_left_out_many({ n: refused });
}

export function syncProblem(problem: string | null, blocked?: MemoryLink['blocked']) {
  if (blocked) return blocked === 'capture' ? m.memory_sync_capture() : m.memory_sync_peer();
  switch (problem) {
    case null:
    case 'offline':
    case 'relay':
    case 'gap': return undefined;
    case 'key': return m.memory_sync_key();
    case 'storage': return m.memory_sync_storage();
    case 'refused': return m.memory_sync_refused();
    case 'apply': return m.memory_sync_apply();
    case 'approval': return m.memory_sync_approval();
    default: return m.memory_sync_failure();
  }
}
