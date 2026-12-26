import { agruparSessoes, isOrq, waitsForUser, type AggSession } from '@hangar/core';
import { orderMachineSections } from '../sessions/machineOrder';
import { isHiddenRow, type SessionSection } from '../sessions/sessionSections';

/** Conversa com campo de mensagem: nem fechada, nem de orquestração, nem de outra pessoa só para acompanhar. */
export const canReceiveShare = (s: AggSession) =>
  s.state !== 'dead' && !isOrq(s) && s.guest_kind !== 'pair' && (!s.outside || s.guest_kind === 'share');

const NO_GROUPS = new Map<string, never>();

/** As conversas que podem receber, por máquina, da mais recente para a mais antiga. As ocultas só aparecem na busca. */
export function shareTargets(rows: AggSession[], search: string, machineOrder: readonly string[], collapsed: ReadonlySet<string>): SessionSection[] {
  const q = search.trim().toLowerCase();
  const shown = rows.filter((r) => canReceiveShare(r)
    && (q ? r.name.toLowerCase().includes(q) || (r.cwd ?? '').toLowerCase().includes(q) : !isHiddenRow(r)));
  const sections = agruparSessoes(shown, 'server')
    .sort((a, b) => a.label.localeCompare(b.label))
    .map((g): SessionSection => {
      const closed = !q && collapsed.has(g.id);
      return {
        id: g.id, label: g.label, color: g.color, total: g.sessions.length, collapsed: closed,
        awaiting: closed ? g.sessions.filter((r) => !r.outside && waitsForUser(r)).length : 0,
        data: closed ? [] : [...g.sessions].sort((a, b) => (b.last_activity ?? 0) - (a.last_activity ?? 0)),
        heads: NO_GROUPS, rowGroups: NO_GROUPS,
      };
    });
  return orderMachineSections(sections, machineOrder);
}
