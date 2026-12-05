import { cotaDaConta, resumoCota } from '@hangar/core';
import type { AggSession, CotaContaResumo } from '@hangar/core';

export function recentSessions(rows: AggSession[], limit: number): AggSession[] {
  // Como na lista: a de fora some junto com a sessão oculta a que está presa.
  const hidden = new Set(rows.filter((r) => r.hidden_from_list).map((r) => `${r.serverId}::${r.name}`));
  return rows
    .filter((r) => r.state !== 'dead' && !r.hidden_from_list && !(r.outside && hidden.has(`${r.outside.localServerId}::${r.outside.localSession}`)))
    .sort((a, b) => (b.last_activity ?? -Infinity) - (a.last_activity ?? -Infinity))
    .slice(0, limit);
}

// Rodapé da gaveta: só a conta ativa, com a cota dela quando há leitura.
export function accountSummary(configs: { path: string; label: string; active?: boolean }[], cotas: CotaContaResumo[]): { label: string; quota: string } | null {
  const active = configs.find((c) => c.active);
  if (!active) return null;
  return { label: active.label, quota: resumoCota(cotaDaConta(cotas, active.path)) };
}

export function initials(label: string): string {
  const words = label.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const letters = words.length > 1 ? words[0][0] + words[1][0] : (words[0] ?? '').slice(0, 2);
  return letters.toUpperCase();
}

// Só faz sentido com mais de uma máquina: com uma, o cabeçalho já diz se ela está ligada.
export function serversOnline(buckets: { loaded: boolean; error: string | null }[]): { online: number; total: number } | null {
  if (buckets.length < 2) return null;
  return { online: buckets.filter((b) => b.loaded && !b.error).length, total: buckets.length };
}
