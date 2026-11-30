import { groupColor, headerTag, TAG_COLOR_HEX, type AggSession, type GlobalGroup, type GroupBy, type MachineIcon } from '@hangar/core';
import { HIDDEN_SECTION_ID, sessionGroupKey, type SessionSection } from './sessionSections';

/** Chip embaixo da busca: etiqueta de grupo (`tag:<rótulo>`) ou máquina (`machine:<servidor>`). */
export type ListChip = { id: string; kind: 'tag' | 'machine'; label: string; color: string; icon?: MachineIcon | null };

const rowKey = (r: { serverId: string; name: string }) => `${r.serverId}::${r.name}`;
const tagId = (label: string) => `tag:${label.toLowerCase()}`;

// Linhas desta lista que cada grupo tem; grupo sem nenhuma aqui não entra.
function groupRows(rows: AggSession[], groups: GlobalGroup[]) {
  const byKey = new Map(rows.map((r) => [rowKey(r), r]));
  return groups.map((g) => g.members.flatMap((mb) => (mb.kind === 'here' ? byKey.get(`${mb.server}::${mb.name}`) ?? [] : [])))
    .filter((list) => list.length > 0);
}

/** Etiquetas dos grupos (pelo rótulo, sem repetir) e, com mais de uma máquina, as máquinas. */
export function listChips(rows: AggSession[], groups: GlobalGroup[], identities: ReadonlyMap<string, string>): ListChip[] {
  const chips = new Map<string, ListChip>();
  for (const list of groupRows(rows, groups)) {
    const tag = headerTag(list, identities);
    const label = tag?.label?.trim();
    if (!label || chips.has(tagId(label))) continue;
    const gid = list.find((r) => r.pair_gid)?.pair_gid ?? '';
    chips.set(tagId(label), { id: tagId(label), kind: 'tag', label, color: TAG_COLOR_HEX[groupColor(gid, tag)] });
  }
  const machines = new Map<string, ListChip>();
  for (const r of rows) {
    if (machines.has(r.serverId)) continue;
    machines.set(r.serverId, { id: `machine:${r.serverId}`, kind: 'machine', label: r.serverLabel, color: r.serverColor, icon: r.machineTag?.icon ?? null });
  }
  return [...chips.values(), ...(machines.size > 1 ? machines.values() : [])];
}

/** Só as linhas do chip: a etiqueta traz o grupo inteiro; sem chip, a lista de sempre. */
export function filterByChip(rows: AggSession[], chip: string | null, groups: GlobalGroup[], identities: ReadonlyMap<string, string>): AggSession[] {
  if (!chip) return rows;
  if (chip.startsWith('machine:')) {
    const server = chip.slice('machine:'.length);
    return rows.filter((r) => r.serverId === server);
  }
  const keep = new Set<string>();
  for (const list of groupRows(rows, groups)) {
    const label = headerTag(list, identities)?.label?.trim();
    if (label && tagId(label) === chip) for (const r of list) keep.add(rowKey(r));
  }
  return rows.filter((r) => keep.has(rowKey(r)));
}

/** O que "Recolher todos" recolhe: blocos de grupo e, por projeto, as seções de projeto; nunca as do topo, as de
 * máquina nem "Ocultas". */
export function collapseAllKeys(sections: SessionSection[], mode: GroupBy): Set<string> {
  const keys = new Set<string>();
  for (const section of sections) {
    for (const head of section.heads.values()) keys.add(head.id);
    if (mode === 'project' && section.label && section.id !== HIDDEN_SECTION_ID && !section.id.startsWith('state:')) {
      keys.add(sessionGroupKey(mode, section.id));
    }
  }
  return keys;
}
