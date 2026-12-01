import { describe, expect, it } from 'vitest';
import { groupGlobal, projectKey, TAG_COLOR_HEX, type AggSession } from '@hangar/core';
import { buildSessionSections, groupLooks, sessionGroupKey } from './sessionSections';
import { collapseAllKeys, filterByChip, listChips } from './listChips';

const nb = { serverId: 'nb', serverLabel: 'notebook', serverColor: '#123456' };
const vm = { serverId: 'vm', serverLabel: 'delphi', serverColor: '#654321' };
const ids = new Map([['nb', 'lab'], ['vm', 'vm']]);
const row = (name: string, at: typeof nb, extra: Partial<AggSession> = {}) => ({ ...at, name, state: 'idle', last_activity: 1, ...extra }) as AggSession;
const rows = [
  row('solta', nb),
  row('ABC-1-front', nb, { pair_gid: 'g1', pair_peers: ['ABC-1-back'], pair_task: 'ABC-1 tela', pair_tag: { label: 'bulas', color: 'pink' } }),
  row('ABC-1-back', nb, { pair_gid: 'g1', pair_peers: ['ABC-1-front'], pair_task: 'ABC-1 tela', pair_tag: { label: 'bulas', color: 'pink' } }),
  row('x', vm, { pair_gid: 'g2', pair_peers: ['y'] }),
  row('y', vm, { pair_gid: 'g2', pair_peers: ['x'] }),
];
const groups = groupGlobal(rows, ids);
const key = (r: AggSession) => `${r.serverId}::${r.name}`;
const looksOf = (list: AggSession[]) => groupLooks(list, groups, ids);

describe('chips de filtro', () => {
  it('etiquetas de grupo e depois as máquinas, cada uma com a sua cor', () => {
    expect(listChips(rows, looksOf(rows))).toEqual([
      { id: 'tag:bulas', kind: 'tag', label: 'bulas', color: TAG_COLOR_HEX.pink },
      { id: 'machine:nb', kind: 'machine', label: 'notebook', color: '#123456', icon: null },
      { id: 'machine:vm', kind: 'machine', label: 'delphi', color: '#654321', icon: null },
    ]);
  });

  it('uma máquina só e nenhum grupo com etiqueta: nada a filtrar', () => {
    const onlyVm = rows.filter((r) => r.serverId === 'vm');
    expect(listChips(onlyVm, looksOf(onlyVm))).toEqual([]);
  });

  it('a etiqueta traz o grupo inteiro; a máquina, só as sessões dela', () => {
    expect(filterByChip(rows, 'tag:bulas', looksOf(rows)).map(key)).toEqual(['nb::ABC-1-front', 'nb::ABC-1-back']);
    expect(filterByChip(rows, 'machine:vm', looksOf(rows)).map(key)).toEqual(['vm::x', 'vm::y']);
    expect(filterByChip(rows, null, looksOf(rows))).toBe(rows);
  });
});

describe('recolher todos', () => {
  it('só blocos de grupo e, agrupando por projeto, as seções de projeto', () => {
    const byServer = buildSessionSections(rows, 'collapsed', 'server', '', new Set(), undefined, groups);
    expect([...collapseAllKeys(byServer, 'server')].sort()).toEqual(['pair:local:nb/g1', 'pair:local:vm/g2']);
    const byProject = buildSessionSections(rows.map((r) => ({ ...r, cwd: '/p/app' })), 'collapsed', 'project', '', new Set(), undefined, groups);
    expect([...collapseAllKeys(byProject, 'project')]).toContain(sessionGroupKey('project', projectKey('/p/app')));
  });
});
