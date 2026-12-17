import { describe, expect, it } from 'vitest';
import type { DreamProject } from './dream';
import { boldParts, dreamAllSummary, sharedDreamNames, visibleDreamProjects, withDreamChanges } from './dreamProjects';

const project = (id: string, enabled: boolean, extra: Partial<DreamProject> = {}): DreamProject => ({
  id, name: id, machines: [], new_sessions: null, enabled, mode: 'key', last_dream_at: null, last_cost_usd: 0, last_run_id: null,
  last_error: null, needs_confirm: false, ...extra,
});

describe('projetos que sonham', () => {
  it('filtra por ligado e busca no nome e na pasta', () => {
    const list = [project('hangar', true), project('promedico', false, { path: '/home/x/sistemas/promedico' }), project('tmp', false)];
    expect(visibleDreamProjects(list, 'on', '').map((p) => p.id)).toEqual(['hangar']);
    expect(visibleDreamProjects(list, 'off', 'SISTEMAS').map((p) => p.id)).toEqual(['promedico']);
    expect(visibleDreamProjects(list, 'all', 'nada')).toEqual([]);
  });

  it('ordena pelo nome sem olhar maiúscula e desempata pela pasta', () => {
    const list = [project('z', false, { name: 'zeta' }), project('p2', false, { name: 'promedico', path: '/home/x/sistemas/promedico' }),
      project('A', false, { name: 'Alfa' }), project('p1', false, { name: 'promedico', path: '/home/x/legado/promedico' })];
    expect(visibleDreamProjects(list, 'all', '').map((p) => p.id)).toEqual(['A', 'p1', 'p2', 'z']);
  });

  it('o "Todos" fica em três estados e só acende o modo comum a todos', () => {
    expect(dreamAllSummary([project('a', false), project('b', false)])).toMatchObject({ on: 0, checked: false, mode: 'key' });
    expect(dreamAllSummary([project('a', true), project('b', false, { mode: 'account' })])).toMatchObject({ on: 1, total: 2, checked: 'mixed', mode: null });
    expect(dreamAllSummary([project('a', true), project('b', true)]).checked).toBe(true);
    expect(dreamAllSummary([]).checked).toBe(false);
  });

  it('mudança otimista troca só o projeto mudado e mantém os outros objetos', () => {
    const list = [project('a', false), project('b', false)];
    const next = withDreamChanges(list, { b: { enabled: true } });
    expect(next[0]).toBe(list[0]);
    expect(next[1].enabled).toBe(true);
  });

  it('só nome repetido pede a pasta; negrito do texto traduzido', () => {
    expect([...sharedDreamNames([project('a', false), project('b', false, { name: 'a' }), project('c', false)])]).toEqual(['a']);
    expect(boldParts('**Chave** usa a chave. **Conta** usa a cota.')).toEqual([
      { text: 'Chave', bold: true }, { text: ' usa a chave. ', bold: false }, { text: 'Conta', bold: true }, { text: ' usa a cota.', bold: false },
    ]);
  });
});
