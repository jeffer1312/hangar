// Avisos do nível de acesso do par e dos convites da empresa. Só a troca entre duas leituras avisa:
// linha ou servidor que aparece pela primeira vez (início do app, troca de servidor) nunca avisa.
import { pairExternals, pairShownName } from './externalPairs';
import type { AggSession } from './types';

/** Convites recebidos que não estavam na leitura anterior; sem leitura anterior (`null`), nenhum. */
export function newReceivedInviteIds(prev: readonly string[] | null, now: readonly string[]): string[] {
  if (!prev) return [];
  const seen = new Set(prev);
  return now.filter((id) => !seen.has(id));
}

export type PairAccessRow = Pick<AggSession, 'serverId' | 'name' | 'guest_kind' | 'access_request' | 'outside' | 'pair_externals' | 'pair_external'>;

/** Retrato de uma leitura: pedido de cada par nas sessões próprias e o acesso de cada sessão de fora. */
export interface PairAccessSnapshot {
  /** `serverId::sessão::alias::sessão do par` → a outra pessoa pediu acesso completo. */
  requested: Map<string, boolean>;
  /** `serverId::sessão` da linha de fora. */
  guest: Map<string, { kind: AggSession['guest_kind']; request: AggSession['access_request'] }>;
}

export type PairAccessNotice =
  | { kind: 'requested'; serverId: string; name: string; owner: string; alias: string }
  | { kind: 'granted' | 'declined' | 'lowered'; serverId: string; name: string; owner: string };

export function pairAccessNotices(prev: PairAccessSnapshot | null, rows: readonly PairAccessRow[]): { snapshot: PairAccessSnapshot; notices: PairAccessNotice[] } {
  const snapshot: PairAccessSnapshot = { requested: new Map(), guest: new Map() };
  const notices: PairAccessNotice[] = [];
  for (const row of rows) {
    if (row.outside) {
      const key = `${row.serverId}::${row.name}`;
      const now = { kind: row.guest_kind ?? null, request: row.access_request ?? null };
      snapshot.guest.set(key, now);
      const before = prev?.guest.get(key);
      if (!before) continue;
      const base = { serverId: row.serverId, name: row.name, owner: pairShownName(row.outside) };
      if (before.kind === 'pair' && now.kind === 'share') notices.push({ kind: 'granted', ...base });
      else if (before.kind === 'share' && now.kind === 'pair') notices.push({ kind: 'lowered', ...base });
      else if (now.kind === 'pair' && before.request === 'pending' && now.request === 'declined') notices.push({ kind: 'declined', ...base });
      continue;
    }
    for (const pair of pairExternals(row)) {
      const key = `${row.serverId}::${row.name}::${pair.alias}::${pair.session}`;
      const requested = pair.requested === true;
      snapshot.requested.set(key, requested);
      if (requested && prev?.requested.get(key) === false) {
        notices.push({ kind: 'requested', serverId: row.serverId, name: row.name, owner: pairShownName(pair), alias: pair.alias });
      }
    }
  }
  return { snapshot, notices };
}
