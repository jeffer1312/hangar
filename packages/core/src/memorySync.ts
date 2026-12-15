import * as m from './paraglide/messages';
import type { MemoryNote } from './privateMemory';

type Peer = {peer: string; local_card: string};
export type SyncCommand =
  | {op: 'status'}
  | {op: 'host'; enabled: boolean}
  | ({op: 'retry'} & Peer)
  | ({op: 'relay'; relay: string | null} & Peer)
  | {op: 'resolve'; id: string; hash: string};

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
}

export type MemoryChoice = Pick<MemoryNote, 'title' | 'body' | 'pinned' | 'kind' | 'validity' | 'updated_at' | 'evidence'> & {hash:string};

export interface MemorySync {
  machine: string;
  peers: string[];
  notes: number;
  head: number;
  hosting: boolean;
  links: MemoryLink[];
  conflicts: {id: string; choices: MemoryChoice[]}[];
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
    default: return m.memory_sync_failure();
  }
}

export interface SyncReview {
  command: SyncCommand;
  description: string;
  label: string;
  danger?: boolean;
}
