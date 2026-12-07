// @vitest-environment happy-dom
import { act, createElement, StrictMode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const state = vi.hoisted(() => ({
  servers: [] as { id: string; label: string; baseUrl: string; token: string }[],
  sessions: { tags: {}, rows: [] as { serverId: string; name: string }[], byServer: [] as { server: { id: string }; loaded?: boolean; error?: string; sessions: unknown[] }[] },
}));
const api = vi.hoisted(() => ({ preview: vi.fn(), start: vi.fn(), ids: {} as Record<string, string | null>, toast: vi.fn() }));
vi.mock('../../stores/servers', () => ({ useServers: (pick: (s: typeof state) => unknown) => pick(state) }));
vi.mock('../../stores/sessions', () => ({ useSessions: (pick: (s: typeof state.sessions) => unknown) => pick(state.sessions) }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: api.toast } }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: () => {} } }));
vi.mock('@hangar/core', async (original) => {
  const core = await original<typeof import('@hangar/core')>();
  return {
    ...core,
    // O dublê devolve o corpo cru; a leitura tolerante é a de verdade.
    getMachineMovePreview: async (...args: unknown[]) => core.readMachineMovePreview(await api.preview(...args), 'nb'),
    startMachineMove: api.start,
    machineIdOf: async (s: { id: string }) => api.ids[s.id] ?? null,
  };
});

import { MachineMoveSheet } from './MachineMoveSheet';

const here = { id: 'pc', label: 'PC', baseUrl: 'http://pc.test:8765', token: 't1' };
const nb = { id: 'nb-app', label: 'Notebook', baseUrl: 'http://nb.test:8765', token: 't2' };
const vm = { id: 'vm-app', label: 'VM', baseUrl: 'http://vm.test:8765', token: 't3' };
const roots: Root[] = [];

beforeEach(() => {
  state.servers = [here, nb, vm];
  state.sessions = { tags: {}, rows: [{ serverId: 'pc', name: 'api' }], byServer: [
    { server: { id: 'pc' }, loaded: true, sessions: [] },
    { server: { id: 'nb-app' }, loaded: true, sessions: [{}, {}] },
    { server: { id: 'vm-app' }, error: 'offline', sessions: [] },
  ] };
  api.ids = { 'nb-app': 'nb', 'vm-app': 'vm' };
  api.preview.mockReset();
  api.start.mockReset();
  api.toast.mockReset();
});
afterEach(async () => { await act(async () => { roots.splice(0).forEach((r) => r.unmount()); }); });

// As promessas dos dublês já vêm resolvidas: basta esvaziar a fila de microtarefas.
const settle = () => act(async () => { for (let i = 0; i < 6; i++) await Promise.resolve(); });

async function render() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  const onDone = vi.fn();
  await act(async () => { root.render(createElement(MachineMoveSheet, { serverId: 'pc', name: 'api', onDone })); });
  await settle();
  return { container, onDone };
}
const goButton = (c: HTMLElement) => Array.from(c.querySelectorAll('button')).find((b) => b.textContent === m.machine_move_go())!;

test('sem outra máquina no app, diz como adicionar', async () => {
  state.servers = [here];
  const { container } = await render();
  expect(container.textContent).toBe(m.machine_move_empty());
});

test('lista as máquinas com o estado, mostra o que vai junto e pede a mudança à máquina da sessão', async () => {
  const preview = { machine: 'nb', ok: true, refusal: null, branch: 'feat/x', local_commits: 3, changed: 5, staged: 2, untracked: 2, bytes: 2048,
    conversation: { mode: 'native', reason: null }, route: 'lan', cwd_there: null, clone: false, ignored_deleted: ['.env'], ignored_left: [], warnings: [] };
  api.preview.mockResolvedValue(preview);
  api.start.mockResolvedValue({ id: 'mv1' });
  const { container, onDone } = await render();
  expect(api.preview).toHaveBeenCalledExactlyOnceWith(here, 'api', 'nb');
  const radios = container.querySelectorAll('[role="radio"]');
  expect(radios[0].getAttribute('aria-label')).toBe(`Notebook, ${m.machine_move_status_has_repo()} · ${m.machine_move_status_sessions({ n: 2 })}`);
  expect(radios[0].getAttribute('aria-checked')).toBe('true');
  expect(radios[1].getAttribute('aria-label')).toBe(`VM, ${m.machine_move_status_offline()}`);
  expect((radios[1] as HTMLButtonElement).disabled).toBe(true);
  expect(container.textContent).toContain('feat/x');
  expect(container.textContent).toContain(m.machine_move_conversation_native());
  expect(container.textContent).toContain(m.machine_move_deleted({ files: '.env' }));
  await act(async () => { goButton(container).click(); });
  expect(api.start).toHaveBeenCalledExactlyOnceWith(here, 'api', 'nb');
  expect(onDone).toHaveBeenCalledOnce();
});

test('máquina que recusa não é escolhível e o botão fica parado; a falha do pedido aparece na folha', async () => {
  api.preview.mockResolvedValue({ machine: 'nb', ok: false, refusal: { code: 'codigo_xyz', detail: 'termine o merge antes' } });
  const refused = await render();
  expect(refused.container.querySelector('[role="radio"]')!.getAttribute('aria-label')).toBe('Notebook, termine o merge antes');
  expect(goButton(refused.container).disabled).toBe(true);

  api.preview.mockResolvedValue({ machine: 'nb', ok: true, bytes: 1 });
  api.start.mockRejectedValue(Object.assign(new Error('409: ocupada'), { status: 409 }));
  const failing = await render();
  await act(async () => { goButton(failing.container).click(); });
  expect(failing.container.textContent).toContain('ocupada');
  expect(failing.onDone).not.toHaveBeenCalled();
});

test('máquina da sessão sem o recurso pede a atualização dela; falha em todas oferece tentar de novo', async () => {
  api.preview.mockRejectedValue(Object.assign(new Error('404: Not Found'), { status: 404, old: true }));
  expect((await render()).container.textContent).toBe(m.machine_move_old_here({ machine: 'PC' }));
  api.preview.mockRejectedValue(new Error('sem rede'));
  const { container } = await render();
  expect(container.textContent).toContain(m.machine_move_error({ error: m.machine_move_status_unread({ error: 'sem rede' }) }));
  api.preview.mockResolvedValue({ machine: 'nb', ok: true });
  await act(async () => { Array.from(container.querySelectorAll('button')).find((b) => b.textContent === m.machine_move_retry())!.click(); });
  await settle();
  expect(goButton(container).disabled).toBe(false);
});

test('máquina fora do ar ao abrir volta a ser lida quando a lista a vê de novo', async () => {
  api.preview.mockResolvedValue({ machine: 'nb', ok: true });
  const { container, root, element } = await renderRoot();
  expect(api.preview).not.toHaveBeenCalledWith(here, 'api', 'vm');
  state.sessions.byServer[2] = { server: { id: 'vm-app' }, loaded: true, sessions: [] };
  await act(async () => { root.render(element()); });
  await settle();
  expect(api.preview).toHaveBeenCalledWith(here, 'api', 'vm');
  expect(container.querySelectorAll('[role="radio"]')[1].getAttribute('aria-label')).not.toContain(m.machine_move_status_offline());
});

test('todas fora do ar também oferecem tentar de novo', async () => {
  state.sessions.byServer[1] = { server: { id: 'nb-app' }, error: 'offline', sessions: [] };
  const { container } = await render();
  expect(Array.from(container.querySelectorAll('button')).some((b) => b.textContent === m.machine_move_retry())).toBe(true);
});

test('no StrictMode a falha do pedido ainda aparece na folha', async () => {
  api.preview.mockResolvedValue({ machine: 'nb', ok: true });
  api.start.mockRejectedValue(Object.assign(new Error('409: ocupada'), { status: 409 }));
  const { container } = await renderRoot(true);
  await act(async () => { goButton(container).click(); });
  expect(container.textContent).toContain('ocupada');
});

async function renderRoot(strict = false) {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  // Elemento novo a cada render: o mesmo objeto faria o React pular a folha.
  const sheet = () => createElement(MachineMoveSheet, { serverId: 'pc', name: 'api', onDone: () => {} });
  const element = () => (strict ? createElement(StrictMode, null, sheet()) : sheet());
  await act(async () => { root.render(element()); });
  await settle();
  return { container, root, element };
}
