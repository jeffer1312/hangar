import { isOwnMachine, type AggSession, type Server } from '@hangar/core';
import { listedRows } from '../bench/listedSessions';
import { isHiddenRow } from './sessionSections';

export function recentSessions(rows: AggSession[], limit: number): AggSession[] {
  // Como na lista: a de fora some junto com a sessão oculta a que está presa.
  const hidden = new Set(rows.filter(isHiddenRow).map((r) => `${r.serverId}::${r.name}`));
  return listedRows(rows)
    .filter((r) => r.state !== 'dead' && !isHiddenRow(r) && !(r.outside && hidden.has(`${r.outside.localServerId}::${r.outside.localSession}`)))
    .sort((a, b) => (b.last_activity ?? -Infinity) - (a.last_activity ?? -Infinity))
    .slice(0, limit);
}

export function initials(label: string): string {
  const words = label.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const letters = words.length > 1 ? words[0][0] + words[1][0] : (words[0] ?? '').slice(0, 2);
  return letters.toUpperCase();
}

// Só as máquinas do dono que não estão pausadas, e só com mais de uma: com uma, o cabeçalho já diz se ela está ligada.
export function serversOnline(buckets: { server: Pick<Server, 'invite' | 'ephemeral' | 'removed' | 'disabled'>; loaded: boolean; error: string | null }[]): { online: number; total: number } | null {
  // A que ainda não respondeu nem falhou fica fora: contaria como desligada no começo do app.
  const own = buckets.filter((b) => isOwnMachine(b.server) && !b.server.disabled && (b.loaded || b.error));
  if (own.length < 2) return null;
  return { online: own.filter((b) => b.loaded && !b.error).length, total: own.length };
}
