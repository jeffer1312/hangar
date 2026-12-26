import { describe, expect, it } from 'vitest';
import type { AggSession } from '@hangar/core';
import { shareTargets } from './shareTargets';

const row = (name: string, over: Partial<AggSession> = {}): AggSession => ({
  name, serverId: 'a', serverLabel: 'notebook', serverColor: '#fff', state: 'idle', cwd: `/p/${name}`, last_activity: 1, ...over,
} as AggSession);
const names = (rows: AggSession[], search = '', collapsed = new Set<string>()) =>
  shareTargets(rows, search, [], collapsed).map((s) => [s.label, ...s.data.map((r) => r.name)]);

describe('shareTargets', () => {
  it('separa por máquina, a mais recente primeiro', () => {
    expect(names([row('velha'), row('nova', { last_activity: 9 }), row('fixo', { serverId: 'b', serverLabel: 'desktop' })]))
      .toEqual([['desktop', 'fixo'], ['notebook', 'nova', 'velha']]);
  });

  it('só oferece conversa com campo de mensagem', () => {
    expect(names([row('morta', { state: 'dead' }), row('orq', { provider: 'orq' }), row('leitura', { guest_kind: 'pair' }), row('ok')]))
      .toEqual([['notebook', 'ok']]);
  });

  it('a máquina recolhida ainda conta quem espera a pessoa', () => {
    const [section] = shareTargets([row('pergunta', { state: 'awaiting_input' }), row('parada')], '', [], new Set(['a']));
    expect(section).toMatchObject({ collapsed: true, data: [], total: 2, awaiting: 1 });
  });

  it('a oculta só aparece na busca, que também abre a máquina recolhida', () => {
    const rows = [row('escondida', { hidden_from_list: true }), row('comum')];
    expect(names(rows)).toEqual([['notebook', 'comum']]);
    expect(names(rows, 'ESCOND', new Set(['a']))).toEqual([['notebook', 'escondida']]);
  });
});
