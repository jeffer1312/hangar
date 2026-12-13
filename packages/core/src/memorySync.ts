import * as m from './paraglide/messages';
import type { MemoryNote } from './privateMemory';

type Peer = {peer: string; local_card: string};
export type SyncCommand =
  | {op: 'status'}
  | {op: 'host'; enabled: boolean}
  | {op: 'offer'; peer: string}
  | {op: 'inspect'; peer: string; card: string}
  | ({op: 'approve'; card: string} & Peer)
  | ({op: 'retry' | 'revoke'} & Peer)
  | ({op: 'pause'; paused: boolean} & Peer)
  | ({op: 'relay'; relay: string | null} & Peer)
  | {op: 'resolve'; id: string; hash: string};

export interface MemoryLink {
  peer: string;
  card: string;
  fingerprint: string;
  approved: boolean;
  paused: boolean;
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
  preview?: {machine: string; fingerprint: string; scope: string} | null;
}

export function syncProblem(problem: string | null, blocked?: MemoryLink['blocked']) {
  if (blocked) return blocked === 'capture' ? m.memory_sync_capture() : m.memory_sync_peer();
  switch (problem) {
    case null: return undefined;
    case 'offline': return m.memory_sync_offline();
    case 'relay': return m.memory_sync_relay_error();
    case 'gap': return m.memory_sync_gap();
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

// A aprovação precisa confirmar o cartão verificado, mesmo que o campo de texto mude.
export function reviewMemoryCard(status: MemorySync, request: Extract<SyncCommand, {op:'inspect'}>): SyncReview {
  const link = status.links.find(item => !item.approved && item.peer === request.peer);
  const remote = status.preview;
  if (!link || !remote || remote.machine !== request.peer || !remote.fingerprint || !remote.scope)
    throw Object.assign(new Error('memory_invalid'), {code: 'memory_invalid'});
  return {
    command: {op: 'approve', peer: link.peer, local_card: link.card, card: request.card},
    label: m.memory_sync_approve(),
    description: [
      m.memory_sync_preview({machine: remote.machine, scope: remote.scope.slice(0,8), fingerprint: remote.fingerprint}),
      m.memory_sync_consent(),
    ].join('\n\n'),
  };
}
