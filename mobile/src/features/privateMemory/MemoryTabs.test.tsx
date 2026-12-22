// @vitest-environment happy-dom
import { act, createElement, useEffect, type ComponentType, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DreamProgress, DreamProject, DreamStatus, Server } from '@hangar/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const api = vi.hoisted(() => ({
  config: vi.fn(), status: vi.fn(), runs: vi.fn(), events: vi.fn(), start: vi.fn(), stop: vi.fn(),
  settings: vi.fn(), places: vi.fn(), stats: vi.fn(), activity: vi.fn(), sync: vi.fn(),
  putConfig: vi.fn(), putProject: vi.fn(), roots: vi.fn(), scan: vi.fn(),
}));
const router = vi.hoisted(() => ({ push: vi.fn(), navigate: vi.fn(), dismissTo: vi.fn() }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getDreamConfig: api.config, getDreamStatus: api.status, getDreamRuns: api.runs, openDreamEvents: api.events, startDream: api.start, stopDream: api.stop,
  memorySettings: api.settings, memoryPlaces: api.places, memoryStats: api.stats, memoryActivity: api.activity, memoryPlace: () => ({ sync: api.sync }),
  putDreamConfig: api.putConfig, putDreamProject: api.putProject, getRootsForServer: api.roots, scanDirForServer: api.scan,
}));
vi.mock('expo-router', () => ({
  useRouter: () => router, useIsFocused: () => true, useFocusEffect: (run: () => void | (() => void)) => useEffect(run, [run]),
  Stack: { Screen: ({ options }: { options: { headerRight?: () => ReactNode } }) => createElement('header', null, options.headerRight?.()) },
}));
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 64 }));
vi.mock('expo-router/unstable-native-tabs', () => {
  const Trigger = Object.assign(({ name, children }: { name: string; children: ReactNode }) => createElement('div', { 'data-tab': name }, children), {
    Label: ({ children }: { children: ReactNode }) => createElement('span', null, children),
    Icon: () => null,
    Badge: ({ hidden, children }: { hidden?: boolean; children: ReactNode }) => (hidden ? null : createElement('b', null, children)),
  });
  return { NativeTabs: Object.assign(({ children }: { children: ReactNode }) => createElement('nav', null, children), { Trigger }) };
});
vi.mock('react-native', async (original) => ({ ...await original<typeof import('react-native')>(), RefreshControl: () => null }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, getBoolean: () => undefined, getNumber: () => undefined, set: () => {}, remove: () => {} }) }));
vi.mock('react-native-keyboard-controller', async () => ({ KeyboardAvoidingView: (await import('react-native')).View }));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
vi.mock('../../stores/sessions', () => ({ useSessions: () => [] }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
// Como a folha de verdade: ao terminar de fechar, avisa quem a abriu.
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ open, children, onDismiss }: { open?: boolean; children: ReactNode; onDismiss?: () => void }) => {
  useEffect(() => { if (open === false) onDismiss?.(); }, [open]);
  return open === false ? null : createElement('aside', null, children);
} }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn(), aviso: vi.fn() } }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: vi.fn(), success: vi.fn(), error: vi.fn(), light: vi.fn() } }));

import { dreamErrorText, dreamFailure } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { toast } from '../../ui/Toast';
import { MemoryDreamTab } from './MemoryDreamTab';
import { MemoryFoldersPage } from './MemoryFoldersPage';
import { MemoryLayout } from './MemoryLayout';
import { MemoryProvider, useMemory } from './MemoryModel';
import { MemoryOutsidePage } from './MemoryOutsidePage';
import { MemoryProjectsTab } from './MemoryProjectsTab';
import { MEMORY_ROUTES } from './memoryRoutes';

const server: Server = { id: 's1', label: 'A', baseUrl: 'https://a.test', token: 't' };
const dreamConfig = { enabled: true, api_key: '', hour: '03:00', project_cap_usd: 1, month_cap_usd: null, machine: '', user_memory: false,
  new_projects_enabled: false, new_projects_mode: 'key', this_machine: 'm1' };
const project = (id: string, enabled: boolean, extra: Partial<DreamProject> = {}): DreamProject => ({
  id, name: id, machines: [], new_sessions: null, enabled, mode: 'key', last_dream_at: null, last_cost_usd: 0, last_run_id: null, last_error: null, needs_confirm: false,
  ...extra,
});
const status = (projects: DreamProject[], extra: Partial<DreamStatus> = {}): DreamStatus => ({
  private_memory: true, projects, month: { month: '', key_usd: 0, account_usd: 0 }, running: null, suggestions: [], last_round_at: null, ...extra,
});
const link = (card: string, pending: number) => ({ card, peer: card, approved: true, pending, problem: null, relay: null, blocked: null });
const round = (row: Partial<DreamProgress['projects'][number]>): DreamProgress => ({
  run_id: 'r1', started_at: '2026-12-01T03:00:00Z', last_activity_at: '2026-12-01T03:01:00Z', spent_usd: 0.5, stopping: false, current: null,
  projects: [{ id: 'a', name: 'a', status: 'done', calls_total: 2, calls_done: 2, cost_usd: 0.5, error: null, notes: null, ...row }],
});

let root: Root;
let container: HTMLDivElement;
let emit: (progress: DreamProgress | null) => void;
const settle = async () => { for (let i = 0; i < 40; i++) await Promise.resolve(); };
const show = (Tab: ComponentType) => act(async () => { root.render(createElement(MemoryProvider, null, createElement(Tab))); await settle(); });
/** Tela empilhada: fora do provedor das abas, como na rota dela. */
const open = (Page: ComponentType) => act(async () => { root.render(createElement(Page)); await settle(); });
const live = (progress: DreamProgress | null) => act(async () => { emit(progress); await settle(); });
const button = (label: string) => container.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
const press = async (label: string) => {
  expect(button(label), label).not.toBeNull();
  await act(async () => { button(label)!.click(); await settle(); });
};

beforeEach(() => {
  for (const f of [...Object.values(api), ...Object.values(router)]) f.mockReset();
  api.config.mockResolvedValue(dreamConfig);
  api.status.mockResolvedValue(status([project('a', true), project('b', false)]));
  api.runs.mockResolvedValue({ runs: [] });
  api.events.mockImplementation((_server: Server, onEvent: typeof emit) => { emit = onEvent; return { onerror: null, close: () => {} }; });
  api.start.mockResolvedValue({ run_id: 'r2' });
  api.stop.mockResolvedValue({});
  api.settings.mockResolvedValue({ enabled: true, semantic: false, summary: 'manual' });
  api.places.mockResolvedValue({ layers: [], team: { drafts: 0, orgs: [] }, projects: [{ id: 'p1', label: 'p1', dir: '/p1', count: 1 }], storage_dir: '/notes',
    team_supported: true, sync_supported: true });
  api.stats.mockResolvedValue({ notes: { total: 1, new_week: 0, daily: [] }, uses: { search: 0, read: 0, empty: 0, daily: [] }, dreams: null, month: null });
  api.activity.mockResolvedValue({ items: [] });
  api.sync.mockResolvedValue({ machine: 'm1', hosting: false, peers: [], links: [link('x', 2), link('y', 0)] });
  useServers.setState({ servers: [server], activeId: server.id, ready: true });
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(() => act(async () => root.unmount()));

it('cinco abas com Notas na frente, o selo de Ajustes com as máquinas esperando e o "Como funciona" no cabeçalho', async () => {
  await act(async () => { root.render(createElement(MemoryLayout)); await settle(); });
  const tabs = [...container.querySelectorAll('[data-tab]')];
  expect(tabs.map((tab) => tab.getAttribute('data-tab'))).toEqual(['index', 'sonho', 'projetos', 'gasto', 'ajustes']);
  expect(tabs[0].textContent).toBe(m.mobile_memory_tab_notes());
  expect(tabs[4].querySelector('b')?.textContent).toBe('1');
  expect(container.querySelectorAll('nav b')).toHaveLength(1);
  await press(m.mobile_memory_how_title());
  expect(router.push).toHaveBeenCalledWith(MEMORY_ROUTES.how);
});

it('Projetos mostra a lista assim que o Sonho responde', async () => {
  await show(MemoryProjectsTab);
  expect(button('a')?.getAttribute('aria-checked')).toBe('true');
  expect(button('b')?.getAttribute('aria-checked')).toBe('false');
});

describe('pastas de projetos', () => {
  const [a, b] = ['/home/eu/Projetos', '/home/eu/promedico'];
  const removeLabel = (folder: string) => m.dream_folders_remove_label({ folder });
  // Aponta para si: com a leitura fora do ar, é o que mantém a tela nela.
  const folderConfig = { ...dreamConfig, machine: 'm1' };
  beforeEach(() => {
    api.config.mockResolvedValue({ ...folderConfig, project_folders: [a, b] });
    api.putConfig.mockImplementation(async (_server: Server, patch: object) => ({ ...folderConfig, ...patch }));
  });

  it('tirar manda a lista inteira sem ela, e a próxima mudança parte do que foi aceito mesmo sem releitura', async () => {
    await open(MemoryFoldersPage);
    api.config.mockRejectedValue(new Error('rede caiu'));
    await press(removeLabel('Projetos'));
    expect(api.putConfig).toHaveBeenLastCalledWith(server, { project_folders: [b] });
    expect(button(removeLabel('Projetos'))).toBeNull();
    await press(removeLabel('promedico'));
    expect(api.putConfig).toHaveBeenLastCalledWith(server, { project_folders: [] });
    expect(container.textContent).toContain(m.dream_folders_empty());
  });

  it('pastas de mesmo nome: cada "Tirar" diz o caminho e tira a certa', async () => {
    const [x, y] = ['/home/eu/a/web', '/home/eu/b/web'];
    api.config.mockResolvedValue({ ...folderConfig, project_folders: [x, y] });
    await open(MemoryFoldersPage);
    expect(button(removeLabel('~/a/web'))).not.toBeNull();
    await press(removeLabel('~/b/web'));
    expect(api.putConfig).toHaveBeenLastCalledWith(server, { project_folders: [x] });
  });

  it('procura que ainda anda ou não leu tudo troca o "Pastas atualizadas" pelo aviso dela', async () => {
    await open(MemoryFoldersPage);
    vi.mocked(toast.ok).mockClear();
    for (const [scan, text] of [['running', m.dream_folders_scan_running()], ['partial', m.dream_folders_scan_partial()]]) {
      api.putConfig.mockResolvedValueOnce({ ...folderConfig, project_folders: [a, b], project_folders_scan: scan });
      await press(removeLabel('Projetos'));
      expect(toast.aviso).toHaveBeenLastCalledWith(text);
    }
    expect(toast.ok).not.toHaveBeenCalled();
    await press(removeLabel('Projetos'));
    expect(toast.ok).toHaveBeenLastCalledWith(m.dream_folders_saved());
  });

  it('leitura que saiu antes da gravação não traz de volta a pasta tirada', async () => {
    await open(MemoryFoldersPage);
    const reads: Array<(config: object) => void> = [];
    api.config.mockImplementation(() => new Promise((ok) => { reads.push(ok); }));
    // O fim da rodada relê a configuração.
    await live(round({ status: 'reading', calls_done: 0 }));
    await live(null);
    expect(reads).toHaveLength(1);
    await press(removeLabel('Projetos'));
    await act(async () => { reads[0]({ ...folderConfig, project_folders: [a, b] }); await settle(); });
    expect(button(removeLabel('Projetos'))).toBeNull();
    await press(removeLabel('promedico'));
    expect(api.putConfig).toHaveBeenLastCalledWith(server, { project_folders: [] });
  });

  it('adicionar sugere as pastas dos projetos, e tocar numa manda a lista inteira', async () => {
    api.config.mockResolvedValue({ ...folderConfig, project_folders: [a] });
    api.status.mockResolvedValue(status([project('p1', false, { path: `${b}/p1` }), project('p2', false, { path: `${b}/p2` }), project('p3', false, { path: `${a}/p3` })]));
    await open(MemoryFoldersPage);
    await press(m.dream_folders_add());
    expect(container.querySelectorAll('aside button')).toHaveLength(2);
    await press(`promedico. ${m.dream_folders_count({ folder: '~/promedico', n: 2 })}`);
    expect(api.putConfig).toHaveBeenCalledWith(server, { project_folders: [a, b] });
    expect(container.querySelector('aside')).toBeNull();
    expect(api.roots).not.toHaveBeenCalled();
  });

  it('procurar outra pasta fecha as sugestões, busca na máquina que sonha e manda a lista inteira', async () => {
    const dreamer: Server = { id: 's2', label: 'B', baseUrl: 'https://b.test', token: 't' };
    useServers.setState({ servers: [server, dreamer], activeId: server.id, ready: true });
    api.config.mockImplementation(async (s: Server) => ({ ...folderConfig, machine: 'm2', this_machine: s.id === 's2' ? 'm2' : 'm1',
      project_folders: s.id === 's2' ? [a] : [] }));
    api.roots.mockResolvedValue([{ name: 'eu', path: '/home/eu' }]);
    api.scan.mockResolvedValue({ entries: [{ name: 'promedico', path: b, is_git: false, has_claude_md: false }] });
    await open(MemoryFoldersPage);
    await press(m.dream_folders_add());
    // Sem sugestão, a folha tem só a busca.
    expect(container.querySelectorAll('aside button')).toHaveLength(1);
    await press(m.dream_folders_search());
    await act(settle);
    expect(container.querySelectorAll('aside')).toHaveLength(1);
    expect(api.roots.mock.calls.map(([s]) => s)).toEqual([dreamer]);
    await press('promedico');
    expect(api.putConfig).toHaveBeenCalledWith(dreamer, { project_folders: [a, b] });
  });

  it('pasta recusada pelo servidor mostra o motivo e a lista fica como estava', async () => {
    api.putConfig.mockRejectedValue(Object.assign(new Error('422'), { status: 422, code: 'dream_invalid_config', envelope: { params: { field: 'project_folders' } } }));
    await open(MemoryFoldersPage);
    await press(removeLabel('Projetos'));
    expect(toast.erro).toHaveBeenLastCalledWith(m.dream_folders_invalid());
    expect(button(removeLabel('Projetos'))).not.toBeNull();
  });

  it('com o Sonho rodando, avisa e trava tirar e adicionar', async () => {
    await open(MemoryFoldersPage);
    await live(round({ status: 'reading', calls_done: 0 }));
    expect(container.textContent).toContain(m.mobile_memory_dream_running_note());
    expect(button(removeLabel('Projetos'))!.disabled).toBe(true);
    expect(button(m.dream_folders_add())!.disabled).toBe(true);
  });

  it('"Fora destas pastas" começa pelos de mais notas, e a releitura muda o número sem trocar a ordem', async () => {
    api.status.mockResolvedValue(status(['a', 'b', 'c'].map((id) => project(`memory:${id}`, false, { name: id, outside: true }))));
    const places = (counts: Record<string, number>) => ({ layers: [], team: { drafts: 0, orgs: [] },
      projects: Object.entries(counts).map(([id, count]) => ({ id, label: id, dir: `/${id}`, count })) });
    const order = () => [...container.querySelectorAll('[role="switch"]')].map((e) => e.getAttribute('aria-label'));
    api.places.mockResolvedValue(places({ a: 2, b: 9, c: 9 }));
    await open(MemoryOutsidePage);
    expect(order()).toEqual(['b', 'c', 'a']);
    api.places.mockResolvedValue(places({ a: 50, b: 9, c: 9 }));
    // Servidor com objeto novo na lista: a página relê.
    await act(async () => { useServers.setState({ servers: [{ ...server }] }); await settle(); });
    expect(container.textContent).toContain(m.mobile_memory_notes_many({ n: '50' }));
    expect(order()).toEqual(['b', 'c', 'a']);
  });

  it('"Fora destas pastas" mostra só os de fora desligados, com as notas, e ligar tira da lista', async () => {
    const outside = (enabled: boolean) => status([project('dentro', false, { folder: a }), project('memory:k', enabled, { name: 'tmp', outside: true }),
      project('ligado', true, { outside: true })]);
    api.status.mockResolvedValue(outside(false));
    api.places.mockResolvedValue({ layers: [], team: { drafts: 0, orgs: [] }, projects: [{ id: 'k', label: 'tmp', dir: '/k', count: 272 }] });
    api.putProject.mockImplementation(async () => { api.status.mockResolvedValue(outside(true)); return { ok: true }; });
    await open(MemoryOutsidePage);
    expect(container.querySelectorAll('[role="switch"]')).toHaveLength(1);
    expect(container.textContent).toContain(m.mobile_memory_notes_many({ n: '272' }));
    await press('tmp');
    expect(api.putProject).toHaveBeenCalledWith(server, 'memory:k', { enabled: true });
    expect(button('tmp')).toBeNull();
    expect(container.textContent).toContain(m.dream_folders_outside_empty());
  });
});

describe('leitura do Sonho que falha', () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });
  const wait = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); await settle(); });
  const failure = new Error('rede caiu');
  const statusFailed = () => m.dream_status_failed({ error: dreamFailure(failure) });

  it('sem o estado, os ajustes seguem na tela com o motivo no lugar dele, e a releitura vem sozinha', async () => {
    api.status.mockRejectedValueOnce(failure).mockRejectedValueOnce(failure);
    await show(MemoryDreamTab);
    expect(container.textContent).toContain('03:00');
    expect(container.textContent).toContain(statusFailed());
    expect(button(m.dream_run_now())).toBeNull();
    await wait(3_000);
    expect(api.status).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain(statusFailed());
    await wait(9_999);
    expect(api.status).toHaveBeenCalledTimes(2);
    await wait(1);
    expect(api.status).toHaveBeenCalledTimes(3);
    expect(container.textContent).not.toContain(statusFailed());
    expect(button(m.dream_run_now())).not.toBeNull();
  });

  it('tentar de novo que falha na configuração diz por quê, em vez de ficar em carregando', async () => {
    api.status.mockRejectedValueOnce(failure);
    await show(MemoryDreamTab);
    api.config.mockRejectedValueOnce(new Error('outra falha'));
    await press(m.lista_tentar_novamente());
    expect(container.textContent).toContain(dreamFailure(new Error('outra falha')));
    expect(container.textContent).not.toContain(m.comum_carregando());
  });

  it('sem a configuração, a aba diz por quê e volta sozinha', async () => {
    api.config.mockRejectedValueOnce(failure);
    await show(MemoryProjectsTab);
    expect(container.textContent).toContain(dreamFailure(failure));
    expect(api.status).not.toHaveBeenCalled();
    await wait(3_000);
    expect(button('a')?.getAttribute('aria-checked')).toBe('true');
    expect(container.textContent).not.toContain(dreamFailure(failure));
  });
});

it('trocar a máquina que sonha durante o puxar relê as rodadas da nova', async () => {
  const other: Server = { id: 's2', label: 'B', baseUrl: 'https://b.test', token: 't' };
  const points = (machine: string) => api.config.mockImplementation(async (s: Server) => ({ enabled: true, api_key: '', hour: '03:00', project_cap_usd: 1,
    month_cap_usd: null, machine, user_memory: false, new_projects_enabled: false, new_projects_mode: 'key', this_machine: s.id === 's1' ? 'm1' : 'm2' }));
  useServers.setState({ servers: [server, other], activeId: server.id, ready: true });
  points('m1');
  let refresh: () => Promise<void> = async () => {};
  await show(() => { refresh = useMemory().refresh; return null; });
  expect(api.runs.mock.lastCall?.[0].id).toBe('s1');

  points('m2');
  let release = () => {};
  api.settings.mockReturnValueOnce(new Promise((done) => { release = () => done({ enabled: true, semantic: false, summary: 'manual' }); }));
  let pulled = Promise.resolve();
  await act(async () => { pulled = refresh(); await settle(); });
  expect(api.runs.mock.lastCall?.[0].id).toBe('s2');
  const before = api.runs.mock.calls.length;
  await act(async () => { release(); await pulled; await settle(); });
  expect(api.runs.mock.calls.slice(before).map(([s]) => s.id)).toEqual(['s2']);
});

describe('ação do topo do Sonho', () => {
  it('sem projeto ligado leva à aba Projetos', async () => {
    api.status.mockResolvedValue(status([project('a', false)]));
    await show(MemoryDreamTab);
    await press(m.mobile_memory_hero_pick());
    expect(router.navigate).toHaveBeenCalledWith(MEMORY_ROUTES.projects);
    expect(api.start).not.toHaveBeenCalled();
  });

  it('com projeto ligado sonha agora; rodando, para', async () => {
    await show(MemoryDreamTab);
    await press(m.dream_run_now());
    expect(api.start).toHaveBeenCalledWith(server);
    await live(round({ status: 'reading', calls_done: 0 }));
    expect(button(m.dream_run_now())).toBeNull();
    await press(m.dream_progress_stop());
    expect(api.stop).toHaveBeenCalledWith(server);
  });

  it('terminou: abre o que mudou naquela rodada', async () => {
    await show(MemoryDreamTab);
    await live(round({}));
    await live(null);
    expect(button(m.dream_run_now())).not.toBeNull();
    await press(m.mobile_memory_hero_changes());
    expect(router.push).toHaveBeenCalledWith({ pathname: '/config/memoria-run', params: { run: 'r1', server: server.id } });
  });

  it('falhou: mostra o motivo e deixa tentar de novo', async () => {
    await show(MemoryDreamTab);
    await live(round({ status: 'failed', error: 'dream_no_credit' }));
    await live(null);
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(dreamErrorText('dream_no_credit'));
    await press(m.dream_progress_retry());
    expect(api.start).toHaveBeenCalledTimes(1);
  });
});
