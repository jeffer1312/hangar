import { groupColor, TAG_COLOR_HEX, type AggSession, type GroupBy, type MachineIcon } from '@hangar/core';
import { pickKey } from '../pair/groupPairs';
import { HIDDEN_SECTION_ID, sessionGroupKey, type ListGroup, type SessionSection } from './sessionSections';

/** Chip embaixo da busca: etiqueta de grupo (`tag:<rótulo>`) ou máquina (`machine:<servidor>`). */
export type ListChip = { id: string; kind: 'tag' | 'machine'; label: string; color: string; icon?: MachineIcon | null };

const tagId = (label: string) => `tag:${label.toLowerCase()}`;

/** Etiquetas dos grupos (pelo rótulo, sem repetir) e, com mais de uma máquina, as máquinas. `looks` vem de
 *  `groupLooks` sobre as mesmas `rows`. */
export function listChips(rows: AggSession[], looks: ReadonlyMap<string, ListGroup>): ListChip[] {
  const chips = new Map<string, ListChip>();
  for (const { tag, gid } of new Set(looks.values())) {
    const label = tag?.label;
    if (!label || chips.has(tagId(label))) continue;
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
export function filterByChip(rows: AggSession[], chip: string | null, looks: ReadonlyMap<string, ListGroup>): AggSession[] {
  if (!chip) return rows;
  if (chip.startsWith('machine:')) {
    const server = chip.slice('machine:'.length);
    return rows.filter((r) => r.serverId === server);
  }
  return rows.filter((r) => {
    const label = looks.get(pickKey(r.serverId, r.name))?.tag?.label;
    return !!label && tagId(label) === chip;
  });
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
