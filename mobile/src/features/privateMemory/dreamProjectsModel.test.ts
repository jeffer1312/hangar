import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { DreamProject, Server } from '@hangar/core';
import { overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';

const api = vi.hoisted(() => ({ one: vi.fn(), many: vi.fn() }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), putDreamProject: api.one, putDreamProjects: api.many }));

import { allSummary, boldParts, saveProjects, sharedNames, visibleProjects, withChanges } from './dreamProjectsModel';

overwriteGetLocale(() => 'pt');
const server: Server = { id: 's1', label: 'A', baseUrl: 'https://a.test', token: 't' };
const project = (id: string, enabled: boolean, extra: Partial<DreamProject> = {}): DreamProject => ({
  id, name: id, machines: [], new_sessions: null, enabled, mode: 'key', last_dream_at: null, last_cost_usd: 0, last_run_id: null,
  last_error: null, needs_confirm: false, ...extra,
});

beforeEach(() => { api.one.mockReset(); api.many.mockReset(); });

describe('projetos que sonham', () => {
  it('filtra por ligado e busca no nome e na pasta', () => {
    const list = [project('hangar', true), project('promedico', false, { path: '/home/x/sistemas/promedico' }), project('tmp', false)];
    expect(visibleProjects(list, 'on', '').map((p) => p.id)).toEqual(['hangar']);
    expect(visibleProjects(list, 'off', 'SISTEMAS').map((p) => p.id)).toEqual(['promedico']);
    expect(visibleProjects(list, 'all', 'nada')).toEqual([]);
  });

  it('o "Todos" fica em três estados e só acende o modo comum a todos', () => {
    expect(allSummary([project('a', false), project('b', false)])).toMatchObject({ on: 0, checked: false, mode: 'key' });
    expect(allSummary([project('a', true), project('b', false, { mode: 'account' })])).toMatchObject({ on: 1, total: 2, checked: 'mixed', mode: null });
    expect(allSummary([project('a', true), project('b', true)]).checked).toBe(true);
    expect(allSummary([]).checked).toBe(false);
  });

  it('mudança otimista troca só o projeto mudado e mantém os outros objetos', () => {
    const list = [project('a', false), project('b', false)];
    const next = withChanges(list, { b: { enabled: true } });
    expect(next[0]).toBe(list[0]);
    expect(next[1].enabled).toBe(true);
  });

  it('só nome repetido pede a pasta; negrito do texto traduzido', () => {
    expect([...sharedNames([project('a', false), project('b', false, { name: 'a' }), project('c', false)])]).toEqual(['a']);
    expect(boldParts('**Chave** usa a chave. **Conta** usa a cota.')).toEqual([
      { text: 'Chave', bold: true }, { text: ' usa a chave. ', bold: false }, { text: 'Conta', bold: true }, { text: ' usa a cota.', bold: false },
    ]);
  });

  it('grava vários pela rota em lote, em partes de mil', async () => {
    api.many.mockResolvedValue({ ok: true, changed: 1 });
    const ids = Array.from({ length: 1500 }, (_, i) => `p${i}`);
    await saveProjects(server, ids, { enabled: true });
    expect(api.many.mock.calls.map((c) => c[1].length)).toEqual([1000, 500]);
    expect(api.many.mock.calls[0][2]).toEqual({ enabled: true });
    expect(api.one).not.toHaveBeenCalled();
  });

  it('servidor sem a rota em lote (404) grava um por vez; outro erro sobe', async () => {
    api.many.mockRejectedValueOnce(Object.assign(new Error('404'), { status: 404 }));
    api.one.mockResolvedValue({ ok: true });
    await saveProjects(server, ['a', 'b'], { mode: 'account' });
    expect(api.one.mock.calls).toEqual([[server, 'a', { mode: 'account' }], [server, 'b', { mode: 'account' }]]);

    api.one.mockReset();
    api.many.mockRejectedValueOnce(Object.assign(new Error('409'), { status: 409, code: 'dream_running' }));
    await expect(saveProjects(server, ['a', 'b'], { enabled: false })).rejects.toMatchObject({ status: 409 });
    expect(api.one).not.toHaveBeenCalled();
  });

  it('um projeto só vai pela rota dele', async () => {
    api.one.mockResolvedValue({ ok: true });
    await saveProjects(server, ['a'], { enabled: true });
    expect(api.one).toHaveBeenCalledWith(server, 'a', { enabled: true });
    expect(api.many).not.toHaveBeenCalled();
  });
});
