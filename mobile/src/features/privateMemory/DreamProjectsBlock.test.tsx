// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DreamConfig, DreamProject, Server } from '@hangar/core';
import { overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';

const api = vi.hoisted(() => ({ one: vi.fn(), many: vi.fn(), config: vi.fn(), push: vi.fn(), refused: vi.fn() }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(), putDreamProject: api.one, putDreamProjects: api.many, putDreamConfig: api.config,
}));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: api.push }) }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: vi.fn(), success: vi.fn(), error: api.refused } }));

import { DreamProjectsBlock } from './DreamProjectsBlock';

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
overwriteGetLocale(() => 'pt');
const server: Server = { id: 's1', label: 'A', baseUrl: 'https://a.test', token: 't' };
const project = (id: string, enabled: boolean, extra: Partial<DreamProject> = {}): DreamProject => ({
  id, name: id, machines: [], new_sessions: null, enabled, mode: 'key', last_dream_at: null, last_cost_usd: 0, last_run_id: null,
  last_error: null, needs_confirm: false, ...extra,
});
const baseConfig = { enabled: true, api_key: '', hour: '01:00', project_cap_usd: 1, month_cap_usd: null, machine: '', user_memory: false, this_machine: 'm' };
const roots: Array<ReturnType<typeof createRoot>> = [];

const status = (projects: DreamProject[]) => ({ projects, month: { month: '', key_usd: 0, account_usd: 0 }, running: null, suggestions: [], last_round_at: null });

function fakeDream(projects: DreamProject[], config: Partial<DreamConfig> = {}) {
  // Como o `act` do useDream: devolve false quando a ação falha, passa o texto de sucesso adiante e relê no fim.
  const reads = { current: 0 };
  const act = vi.fn(async (run: () => Promise<unknown>, _ok?: string) => {
    try { await run(); return true; } catch { return false; } finally { reads.current++; }
  });
  return { status: status(projects), config: { ...baseConfig, ...config }, dreamer: server, busy: false, act, reads, progress: null, finished: null };
}
/** O `act` cuja releitura falhou: a gravação respondeu, a tela não recebeu leitura nova. */
const readFails = async (run: () => Promise<unknown>) => { try { await run(); return true; } catch { return false; } };
async function show(d: ReturnType<typeof fakeDream>) {
  const container = document.createElement('div');
  const root = createRoot(container); roots.push(root);
  await act(async () => root.render(createElement(DreamProjectsBlock, { d: d as never })));
  return container;
}
/** Uma leitura nova chegou: o mesmo bloco com o estado que o servidor devolveu. */
async function reread(d: ReturnType<typeof fakeDream>, projects: DreamProject[]) {
  d.reads.current++;
  d.status = status(projects);
  await act(async () => roots[roots.length - 1].render(createElement(DreamProjectsBlock, { d: { ...d } as never })));
}
const byLabel = (c: HTMLElement, label: string) => [...c.querySelectorAll('[aria-label]')].filter((e) => e.getAttribute('aria-label') === label) as HTMLElement[];
const press = (el: HTMLElement) => act(async () => el.click());
async function type(c: HTMLElement, text: string) {
  const input = c.querySelector('textarea')!;
  input.value = text;
  await act(async () => { input.dispatchEvent(new Event('input', { bubbles: true })); });
}

beforeEach(() => { for (const f of Object.values(api)) f.mockReset(); });
afterEach(async () => { for (const root of roots.splice(0)) await act(async () => root.unmount()); });

describe('bloco Projetos que sonham', () => {
  it('"Sonhar todos" misto liga os visíveis na hora e volta atrás quando o servidor recusa', async () => {
    let fail!: (e: unknown) => void;
    api.many.mockReturnValue(new Promise((_, reject) => { fail = reject; }));
    // "a" já sonhou: só quem nunca sonhou diz que sonha na próxima noite.
    const d = fakeDream([project('a', true, { last_dream_at: '2026-12-01T03:00:00Z' }), project('b', false), project('c', false)]);
    const c = await show(d);
    const all = byLabel(c, 'Sonhar todos')[0];
    expect(all.getAttribute('aria-checked')).toBe('mixed');
    expect(c.textContent).toContain('1 de 3 sonham');

    await press(all);
    expect(api.many).toHaveBeenCalledWith(server, ['a', 'b', 'c'], { enabled: true });
    expect(d.act.mock.calls[0][1]).toBe('3 projetos sonham');
    expect(byLabel(c, 'b')[0].getAttribute('aria-checked')).toBe('true');
    expect(c.textContent).toContain('sonha na próxima noite');

    await act(async () => { fail(Object.assign(new Error('409'), { status: 409 })); });
    expect(byLabel(c, 'b')[0].getAttribute('aria-checked')).toBe('false');
    expect(all.getAttribute('aria-checked')).toBe('mixed');
    expect(c.textContent).not.toContain('sonha na próxima noite');
  });

  it('toque recusado por outra ação em curso volta e vibra, sem apagar a mudança que ainda está no ar', async () => {
    let save!: (v: unknown) => void;
    api.one.mockReturnValue(new Promise((ok) => { save = ok; }));
    const d = fakeDream([project('a', false)]);
    const c = await show(d);
    await press(byLabel(c, 'a')[0]);
    expect(byLabel(c, 'a')[0].getAttribute('aria-checked')).toBe('true');

    d.act.mockImplementationOnce(async () => false);
    const modes = () => [...byLabel(c, 'a: Quem paga')[0].querySelectorAll('[role="radio"]')].map((b) => b.getAttribute('aria-checked'));
    await press(byLabel(c, 'a: Quem paga')[0].querySelectorAll('[role="radio"]')[1] as HTMLElement);
    expect(api.refused).toHaveBeenCalledTimes(1);
    expect(modes()).toEqual(['true', 'false']);
    expect(byLabel(c, 'a')[0].getAttribute('aria-checked')).toBe('true');

    await act(async () => { save({ ok: true }); });
    expect(byLabel(c, 'a')[0].getAttribute('aria-checked')).toBe('false');
  });

  it('resposta de um envio velho não apaga a mudança mais nova do mesmo projeto', async () => {
    const saves: Array<(v: unknown) => void> = [];
    api.one.mockImplementation(() => new Promise((ok) => { saves.push(ok); }));
    const c = await show(fakeDream([project('a', false)]));
    const modes = () => [...byLabel(c, 'a: Quem paga')[0].querySelectorAll('[role="radio"]')].map((b) => b.getAttribute('aria-checked'));
    await press(byLabel(c, 'a')[0]);
    await press(byLabel(c, 'a: Quem paga')[0].querySelectorAll('[role="radio"]')[1] as HTMLElement);
    expect(modes()).toEqual(['false', 'true']);

    await act(async () => { saves[0]({ ok: true }); });
    expect(modes()).toEqual(['false', 'true']);
    expect(byLabel(c, 'a')[0].getAttribute('aria-checked')).toBe('true');
    await act(async () => { saves[1]({ ok: true }); });
    expect(modes()).toEqual(['true', 'false']);
    expect(api.refused).not.toHaveBeenCalled();
  });

  it('filtro e busca valem para o "Todos"; busca sem resultado diz que não achou', async () => {
    api.many.mockResolvedValue({ ok: true, changed: 2 });
    const c = await show(fakeDream([project('a', true), project('b', false), project('c', false, { mode: 'account' })]));
    await press(byLabel(c, 'Desligados')[0]);
    expect(c.textContent).toContain('Todos os 2 filtrados');
    // Os dois desligados pagam de jeitos diferentes: nenhum lado do Chave/Conta do "Todos" aceso.
    const allModes = byLabel(c, 'Quem paga')[0].querySelectorAll('[role="radio"]');
    expect([...allModes].map((b) => b.getAttribute('aria-checked'))).toEqual(['false', 'false']);
    await press(allModes[1] as HTMLElement);
    expect(api.many).toHaveBeenCalledWith(server, ['b', 'c'], { mode: 'account' });

    await type(c, 'c');
    expect(c.textContent).toContain('O projeto filtrado');
    await type(c, 'zzz');
    expect(c.textContent).toContain('Nenhum projeto com esse nome');
  });

  it('mostra 8 em ordem do nome, depois mais 20; a pasta aparece só no nome repetido', async () => {
    const list = Array.from({ length: 30 }, (_, i) => project(`z${String(i).padStart(2, '0')}`, false));
    list[0] = project('x1', false, { name: 'promedico', path: '/home/eu/sistemas/promedico' });
    list[1] = project('x2', false, { name: 'promedico', path: '/home/eu/Projetos/promedico' });
    list[2] = project('x3', false, { name: 'unico', path: '/home/eu/unico' });
    const c = await show(fakeDream(list));
    expect(c.textContent).toContain('~/sistemas/promedico');
    expect(c.textContent).toContain('~/Projetos/promedico');
    expect(c.textContent).not.toContain('~/unico');
    expect(c.textContent!.indexOf('~/Projetos/promedico')).toBeLessThan(c.textContent!.indexOf('~/sistemas/promedico'));
    expect(byLabel(c, 'Mostrar mais 22')).toHaveLength(1);
    await press(byLabel(c, 'Mostrar mais 22')[0]);
    expect(byLabel(c, 'Mostrar mais 2')).toHaveLength(1);
  });

  it('gravação aceita com releitura que falhou fica na tela até chegar uma leitura nova', async () => {
    api.one.mockResolvedValue({ ok: true });
    const d = fakeDream([project('a', false)]);
    d.act.mockImplementationOnce(readFails);
    const c = await show(d);
    await press(byLabel(c, 'a')[0]);
    expect(byLabel(c, 'a')[0].getAttribute('aria-checked')).toBe('true');

    // A leitura nova manda, mesmo dizendo outra coisa (outra máquina mudou depois).
    await reread(d, [project('a', false)]);
    expect(byLabel(c, 'a')[0].getAttribute('aria-checked')).toBe('false');
  });

  it('lote que parou no meio mantém só o que o servidor gravou', async () => {
    api.many.mockRejectedValue(Object.assign(new Error('500'), { status: 500, applied: 1 }));
    const d = fakeDream([project('a', false), project('b', false)]);
    d.act.mockImplementationOnce(readFails);
    const c = await show(d);
    await press(byLabel(c, 'Sonhar todos')[0]);
    expect(api.many).toHaveBeenCalledWith(server, ['a', 'b'], { enabled: true });
    expect(byLabel(c, 'a')[0].getAttribute('aria-checked')).toBe('true');
    expect(byLabel(c, 'b')[0].getAttribute('aria-checked')).toBe('false');
  });

  it('sem projeto ainda, "Projetos novos" aparece sozinho', async () => {
    const c = await show(fakeDream([], { new_projects_enabled: false, new_projects_mode: 'key' } as Partial<DreamConfig>));
    expect(byLabel(c, 'Projetos novos sonham')).toHaveLength(1);
    expect(byLabel(c, 'Sonhar todos')).toHaveLength(0);
    expect(c.querySelector('textarea')).toBeNull();
    expect(c.textContent).not.toContain('Nenhum projeto');

    const old = await show(fakeDream([]));
    expect(old.textContent).toBe('');
  });

  it('"Projetos novos" grava na configuração e some com servidor que não conhece o campo', async () => {
    api.config.mockResolvedValue({});
    const old = await show(fakeDream([project('a', false)]));
    expect(byLabel(old, 'Projetos novos sonham')).toHaveLength(0);

    const c = await show(fakeDream([project('a', false)], { new_projects_enabled: false, new_projects_mode: 'key' } as Partial<DreamConfig>));
    expect(c.textContent).toContain('Entram desligados');
    await press(byLabel(c, 'Projetos novos sonham')[0]);
    expect(api.config).toHaveBeenCalledWith(server, { new_projects_enabled: true });
  });
});
