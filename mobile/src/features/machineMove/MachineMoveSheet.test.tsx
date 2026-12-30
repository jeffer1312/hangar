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
const api = vi.hoisted(() => ({ preview: vi.fn(), start: vi.fn(), ids: {} as Record<string, string | null> }));
vi.mock('../../stores/servers', () => ({ useServers: (pick: (s: typeof state) => unknown) => pick(state) }));
vi.mock('../../stores/sessions', () => ({ useSessions: (pick: (s: typeof state.sessions) => unknown) => pick(state.sessions) }));
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: () => {}, success: () => {}, error: () => {} } }));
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
});
afterEach(async () => { await act(async () => { roots.splice(0).forEach((r) => r.unmount()); }); });

// As promessas dos dublês já vêm resolvidas: basta esvaziar a fila de microtarefas.
const settle = () => act(async () => { for (let i = 0; i < 6; i++) await Promise.resolve(); });

async function render() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  const onDone = vi.fn(), onOpen = vi.fn();
  const element = () => createElement(MachineMoveSheet, { serverId: 'pc', name: 'api', onDone, onOpen });
  await act(async () => { root.render(element()); });
  await settle();
  return { container, onDone, onOpen, refresh: async () => { await act(async () => { root.render(element()); }); await settle(); } };
}
const button = (c: HTMLElement, text: string) => Array.from(c.querySelectorAll('button')).find((b) => b.textContent === text)!;
const goButton = (c: HTMLElement) => button(c, m.machine_move_go_to({ machine: 'Notebook' }));
/** A máquina, o cartão ou a etiqueta pelo começo do rótulo. */
const labeled = (c: HTMLElement, name: string) => Array.from(c.querySelectorAll<HTMLButtonElement>('[role="radio"], [role="checkbox"]')).find((b) => b.getAttribute('aria-label')?.startsWith(`${name}, `))!;
const checked = (c: HTMLElement, name: string) => labeled(c, name).getAttribute('aria-checked');

test('sem outra máquina no app, diz como adicionar', async () => {
  state.servers = [here];
  const { container } = await render();
  expect(container.textContent).toBe(m.machine_move_empty());
});

test('lista as máquinas com o estado, mostra o que vai junto e pede a mudança à máquina da sessão', async () => {
  const preview = { machine: 'nb', ok: true, refusal: null, branch: 'feat/x', local_commits: 3, changed: 5, staged: 2, untracked: 2, bytes: 2048,
    conversation: { mode: 'native', reason: null }, route: 'lan', cwd_there: null, clone: false, ignored_deleted: ['.env'], ignored_left: [], warnings: [] };
  api.preview.mockResolvedValue(preview);
  api.start.mockResolvedValue({ id: 'mv1', others: [] });
  const { container, onDone } = await render();
  expect(api.preview).toHaveBeenCalledExactlyOnceWith(here, 'api', 'nb');
  expect(labeled(container, 'Notebook').getAttribute('aria-label')).toBe(`Notebook, ${m.machine_move_status_has_repo()} · ${m.machine_move_status_sessions({ n: 2 })}`);
  expect(checked(container, 'Notebook')).toBe('true');
  expect(labeled(container, 'VM').getAttribute('aria-label')).toBe(`VM, ${m.machine_move_status_offline()}`);
  expect(labeled(container, 'VM').disabled).toBe(true);
  expect(container.textContent).toContain('feat/x');
  expect(container.textContent).toContain(m.machine_move_weight_whole_one());
  expect(container.textContent).toContain(m.machine_move_deleted({ files: '.env' }));
  await act(async () => { goButton(container).click(); });
  // Servidor de antes: nada além da máquina no pedido.
  expect(api.start).toHaveBeenCalledExactlyOnceWith(here, 'api', 'nb', undefined);
  expect(container.textContent).toContain(m.machine_move_taking({ machine: 'Notebook' }));
  await act(async () => { button(container, m.machine_move_leave_taking()).click(); });
  expect(onDone).toHaveBeenCalledOnce();
});

test('máquina que recusa não é escolhível e o botão fica parado; a falha do pedido aparece na folha', async () => {
  api.preview.mockResolvedValue({ machine: 'nb', ok: false, refusal: { code: 'codigo_xyz', detail: 'termine o merge antes' } });
  const refused = await render();
  expect(labeled(refused.container, 'Notebook').getAttribute('aria-label')).toBe('Notebook, termine o merge antes');
  expect(Array.from(refused.container.querySelectorAll('button')).at(-1)!.disabled).toBe(true);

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
  expect(labeled(container, 'VM').getAttribute('aria-label')).not.toContain(m.machine_move_status_offline());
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
  const sheet = () => createElement(MachineMoveSheet, { serverId: 'pc', name: 'api', onDone: () => {}, onOpen: () => {} });
  const element = () => (strict ? createElement(StrictMode, null, sheet()) : sheet());
  await act(async () => { root.render(element()); });
  await settle();
  return { container, root, element };
}

const MB = 1024 * 1024;
const row = (name: string, extra: object = {}) => ({ name, provider: 'claude', state: 'idle', last_activity: 1, pair_gid: 'g1', ...extra });
/** A prévia de um servidor que leva o grupo e os arquivos; `folder` diz quem divide a pasta. */
const full = (extra: object = {}) => ({ machine: 'nb', ok: true, refusal: null, branch: 'feat/x', bytes: 1000, conversation: { mode: 'native', reason: null, bytes: 5000 }, route: 'lan',
  files_room: 900 * MB, deletes: false, folder: '/p/app', ignored: [], fresh: [], ...extra });

test('o grupo entra pelo cartão e vai junto, com o que cada sessão respondeu', async () => {
  state.sessions.byServer[0] = { server: { id: 'pc' }, loaded: true, sessions: [row('api'), row('site'), row('docs'), row('solta', { pair_gid: null })] };
  api.preview.mockImplementation(async (_: unknown, name: string) => full({ folder: `/p/${name}` }));
  api.start.mockResolvedValue({ id: 'mv1', others: [{ session: 'site', id: 'mv2', refusal: null }, { session: 'docs', id: null, refusal: { code: 'codigo_xyz', detail: 'nome ocupado lá' } }] });
  const { container, onOpen, refresh } = await render();
  expect(checked(container, 'api')).toBe('true');
  expect(checked(container, 'site')).toBe('false');
  expect(labeled(container, 'solta')).toBeUndefined();
  await act(async () => { labeled(container, 'site').click(); });
  await act(async () => { labeled(container, 'docs').click(); });
  await act(async () => { button(container, m.machine_move_take({ n: 3, machine: 'Notebook' })).click(); });
  expect(api.start.mock.calls[0]![3]).toEqual({ files: [], leave: [], also: [{ name: 'site', files: [], leave: [] }, { name: 'docs', files: [], leave: [] }] });
  expect(container.textContent).toContain(m.machine_move_step_failed({ reason: 'nome ocupado lá' }));
  // As duas aceitas saem daqui depois de abrir lá: acabou, com duas das três.
  state.sessions = { ...state.sessions, byServer: [{ server: { id: 'pc' }, loaded: true, sessions: [row('docs')] },
    { server: { id: 'nb-app' }, loaded: true, sessions: [row('api'), row('site')] }, state.sessions.byServer[2]!] };
  await refresh();
  expect(container.textContent).toContain(m.machine_move_end_some({ n: 2, total: 3, machine: 'Notebook' }));
  await act(async () => { button(container, m.machine_move_open_there({ machine: 'Notebook' })).click(); });
  expect(onOpen).toHaveBeenCalledExactlyOnceWith('nb-app', 'api');
});

test('a companheira que a outra máquina recusa não entra', async () => {
  state.sessions.byServer[0] = { server: { id: 'pc' }, loaded: true, sessions: [row('api'), row('site')] };
  api.preview.mockImplementation(async (_: unknown, name: string) => (name === 'api' ? full() : { machine: 'nb', ok: false, refusal: { code: 'codigo_xyz', detail: 'termine o merge antes' } }));
  const { container } = await render();
  expect(labeled(container, 'site').disabled).toBe(true);
  expect(container.textContent).toContain('site: termine o merge antes');
});

test('o que pode ter senha começa desmarcado e só vai o marcado', async () => {
  api.preview.mockResolvedValue(full({ deletes: true, ignored: [{ path: '.env', bytes: 200, keep: true, hint: 'secret' }, { path: 'dados.db', bytes: 5 * MB, keep: true, hint: null }] }));
  api.start.mockResolvedValue({ id: 'mv1', others: [] });
  const { container } = await render();
  expect(checked(container, '.env')).toBe('false');
  expect(checked(container, 'dados.db')).toBe('true');
  expect(container.textContent).toContain(m.machine_move_deleted({ files: '.env' }));
  await act(async () => { labeled(container, 'dados.db').click(); });
  await act(async () => { labeled(container, '.env').click(); });
  await act(async () => { goButton(container).click(); });
  expect(api.start.mock.calls[0]![3]).toEqual({ files: ['.env'], leave: [], also: [] });
});

test('arquivos novos acima do limite: o botão só anda depois de desmarcar, e a pasta daqui fica', async () => {
  api.preview.mockResolvedValue(full({ ok: false, refusal: { code: 'transfer_too_large' }, over: 200 * MB, deletes: true, bytes: 750 * MB,
    fresh: [{ path: 'videos/', bytes: 700 * MB }, { path: 'nota.md', bytes: 20 }] }));
  api.start.mockResolvedValue({ id: 'mv1', others: [] });
  const { container } = await render();
  expect(checked(container, 'videos')).toBe('true');
  expect(goButton(container).disabled).toBe(true);
  expect(container.textContent).not.toContain(m.machine_move_folder_stays());
  await act(async () => { labeled(container, 'videos').click(); });
  expect(goButton(container).disabled).toBe(false);
  expect(container.textContent).toContain(m.machine_move_folder_stays());
  await act(async () => { goButton(container).click(); });
  expect(api.start.mock.calls[0]![3]).toEqual({ files: [], leave: ['videos/'], also: [] });
});
