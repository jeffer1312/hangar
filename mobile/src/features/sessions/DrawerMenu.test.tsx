// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { rotuloEstado } from '@hangar/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const nav = vi.hoisted(() => ({ push: vi.fn(), order: [] as string[] }));
const recentRenders = vi.hoisted(() => ({ count: 0 }));
vi.mock('react-native', async (original) => {
  const actual = await original<typeof import('react-native')>();
  return { ...actual, Pressable: (props: import('react-native').PressableProps) => {
    if (props.accessibilityLabel?.startsWith('mobile-menu,')) recentRenders.count++;
    return createElement(actual.Pressable, props);
  } };
});
const state = vi.hoisted(() => ({
  rows: [
    { serverId: 'casa', serverLabel: 'Casa', name: 'antiga', provider: 'kimi', state: 'idle', last_activity: 1 },
    { serverId: 'casa', serverLabel: 'Casa', name: 'mobile-menu', provider: 'codex', state: 'working', last_activity: 9, headless: true },
    { serverId: 'trabalho', serverLabel: 'Trabalho', name: 'pm19016', provider: 'claude', state: 'awaiting_input', last_activity: 5 },
    { serverId: 'casa', name: 'encerrada', state: 'dead', last_activity: 10 },
  ],
  server: { id: 'casa', label: 'Casa', baseUrl: 'http://x', token: 't' },
  openVoice: vi.fn(),
  connect: { ready: true, account: { name: 'Jefferson Felizardo' } as { name: string } | null, email: { email: 'j@exemplo.com', pending: null }, emailSupported: true, load: vi.fn(async () => {}), refreshEmail: vi.fn(async () => {}) },
}));
vi.mock('expo-router', () => {
  const router = { push: (p: string) => { nav.order.push(`push:${p}`); nav.push(p); } };
  return { useRouter: () => router };
});
vi.mock('../../stores/sessions', () => ({ useSessions: (pick: (s: unknown) => unknown) => pick({ rows: state.rows, byServer: [
  { server: state.server, sessions: [], error: null, loaded: true },
  { server: { id: 'trabalho', label: 'Trabalho' }, sessions: [], error: 'offline', loaded: true },
] }) }));
vi.mock('../../stores/aparencia', () => ({ useAparencia: (pick: (s: unknown) => unknown) => pick({ hideChildSessions: false }) }));
vi.mock('../connect/connectStore', () => ({
  useConnect: Object.assign((pick: (s: unknown) => unknown) => pick(state.connect), { getState: () => state.connect }),
}));
vi.mock('../../stores/servers', () => ({
  useServers: (pick: (s: unknown) => unknown) => pick({ activeId: 'casa', servers: [state.server] }),
}));
// O ícone tem os testes dele na tela de Status; aqui só importa que ele está no cabeçalho.
vi.mock('../status/HealthIcon', () => ({
  HealthIcon: ({ onNavigate }: { onNavigate?: () => void }) => createElement('span', { 'data-health-icon': '', onClick: onNavigate }),
}));
vi.mock('../voice/liveVoiceStore', () => ({ useLiveVoice: { getState: () => ({ openFor: state.openVoice }) } }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  readReviewSources: async () => [{ server: state.server, error: '', loading: false, listing: { hosts: [], reviews: [
    { url: 'u1', state: 'open', review_requested: true, mine: false, sessions: [] },
    { url: 'u2', state: 'open', review_requested: false, mine: true, pipeline: 'failed', sessions: [] },
    { url: 'u3', state: 'open', review_requested: false, mine: true, pipeline: 'success', conflicts: false, open_threads: 0, sessions: [] },
  ] } }],
  fetchCostsForServer: async () => ({ applied: { period: '1d' }, totals: { key: 'totals', cost: 4.1, input: 0, output: 0, cache_write: 0, cache_read: 0 } }),
}));

const { DrawerMenu } = await import('./DrawerMenu');
const { dollars } = await import('../usage/costs-model');

let host: HTMLDivElement;
let root: Root;
const onClose = vi.fn(() => { nav.order.push('close'); });
const onOpenServers = vi.fn();
const onDismiss = vi.fn();
beforeEach(async () => {
  nav.push.mockClear(); nav.order.length = 0; onClose.mockClear(); onOpenServers.mockClear(); onDismiss.mockClear(); state.openVoice.mockClear();
  state.connect.account = { name: 'Jefferson Felizardo' };
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root.render(createElement(DrawerMenu, { open: true, onClose, onDismiss, onOpenServers })));
});
afterEach(() => { act(() => root.unmount()); host.remove(); });

const byLabel = (label: string) => [...host.querySelectorAll('[role="button"], button')]
  .find((el) => el.getAttribute('aria-label') === label || el.textContent === label) as HTMLElement | undefined;
const startsWith = (label: string) => [...host.querySelectorAll('[role="button"], button')]
  .find((el) => el.getAttribute('aria-label')?.startsWith(label)) as HTMLElement | undefined;

it('callback inline novo não redesenha recente e o toque usa o fechamento atual', async () => {
  const renders = recentRenders.count;
  await act(async () => root.render(createElement(DrawerMenu, {
    open: true, onClose: () => { nav.order.push('latest-close'); }, onDismiss, onOpenServers,
  })));
  expect(recentRenders.count).toBe(renders);
  act(() => startsWith('mobile-menu,')!.click());
  expect(nav.order).toEqual(['latest-close', 'push:/s/casa/mobile-menu']);
  expect(onClose).not.toHaveBeenCalled();
});

it('o cabeçalho da gaveta traz o ícone de saúde antes do nome', () => {
  const head = host.querySelector('[role="header"]')!.parentElement!.parentElement!;
  expect(head.firstElementChild!.hasAttribute('data-health-icon')).toBe(true);
});

it('o painel do ícone, ao levar a outra tela, fecha a gaveta', () => {
  act(() => (host.querySelector('[data-health-icon]') as HTMLElement).click());
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(nav.push).not.toHaveBeenCalled();
});

it('Nova sessão fecha a gaveta e abre o formulário completo', () => {
  act(() => byLabel(m.sessao_nova())!.click());
  expect(nav.order).toEqual(['close', 'push:/create']);
});

it('recentes: mais novas primeiro, sem encerradas', () => {
  const names = ['mobile-menu', 'pm19016', 'antiga'].map((n) => startsWith(`${n},`));
  expect(names.every(Boolean)).toBe(true);
  expect(startsWith('encerrada')).toBeUndefined();
  expect(startsWith('pm19016,')!.getAttribute('aria-label')).toBe(`pm19016, ${rotuloEstado('awaiting_input')}, Trabalho`);
  act(() => startsWith('pm19016,')!.click());
  expect(nav.push).toHaveBeenLastCalledWith('/s/trabalho/pm19016');
});

it('recentes usam avatar com estado e mostram só nome e máquina em duas linhas compactas', () => {
  for (const name of ['mobile-menu', 'pm19016', 'antiga']) {
    const row = startsWith(`${name},`)!;
    const avatar = row.querySelector('[testid="session-avatar"]') as HTMLElement | null;
    expect(avatar).not.toBeNull();
    expect(parseFloat(avatar!.style.width)).toBeLessThan(36);
    expect(parseFloat(row.style.minHeight)).toBeGreaterThanOrEqual(44);
    expect(parseFloat(row.style.minHeight)).toBeLessThanOrEqual(48);
    expect(row.querySelector('[testid="session-avatar-ring"]')).not.toBeNull();
    const serverLabel = name === 'pm19016' ? 'Trabalho' : 'Casa';
    const serverText = [...row.querySelectorAll('span')].find((el) => el.textContent === serverLabel)!;
    expect(serverText.previousElementSibling?.tagName.toLowerCase()).toBe('svg');
    expect(row.textContent).toBe(`${name}${serverLabel}`);
    expect(row.getAttribute('aria-label')).toContain(name === 'pm19016' ? 'Trabalho' : 'Casa');
  }
  expect(startsWith('mobile-menu,')!.querySelector('[testid="session-avatar-dot"]')).not.toBeNull();
  expect(startsWith('antiga,')!.querySelector('[testid="session-avatar-badge"]')).not.toBeNull();
});

it('recentes mostram o sinal e anunciam sessão sem terminal', () => {
  const headless = startsWith('mobile-menu,')!;
  const signal = headless.querySelector(`[role="image"][aria-label="${m.criar_modo_exec_headless()}"]`);
  expect(signal).not.toBeNull();
  expect(headless.getAttribute('aria-label')).toContain(m.criar_modo_exec_headless());
  expect(signal?.previousElementSibling?.textContent).toBe('mobile-menu');
  expect(startsWith('pm19016,')!.querySelector('[role="image"]')).toBeNull();
});

it('Início só fecha a gaveta; Servidores abre a folha de servidores', () => {
  act(() => startsWith(m.menu_inicio())!.click());
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(nav.push).not.toHaveBeenCalled();
  act(() => startsWith(m.maquinas_titulo())!.click());
  expect(onOpenServers).toHaveBeenCalledTimes(1);
});

it('Conversa por voz abre a chamada do servidor ativo', () => {
  act(() => byLabel(m.drawer_voice())!.click());
  expect(state.openVoice).toHaveBeenCalledWith('casa', '');
});

it('Revisões mostra quantas pedem você, na mesma conta da tela de Revisões', async () => {
  await act(async () => {});
  expect(startsWith(m.native_review_title())!.getAttribute('aria-label')).toBe(`${m.native_review_title()}, 2`);
});

it('o cabeçalho diz se a máquina ativa está conectada', () => {
  expect(host.textContent).toContain(`Casa · ${m.drawer_status_connected()}`);
});

it('o X só fecha a gaveta, sem navegar (no chat, onClose voltaria ao Início)', () => {
  act(() => byLabel(m.native_close())!.click());
  expect(onDismiss).toHaveBeenCalledTimes(1);
  expect(onClose).not.toHaveBeenCalled();
  expect(nav.push).not.toHaveBeenCalled();
});

it('Custos mostra o gasto de hoje e Servidores quantas máquinas estão ligadas', async () => {
  await act(async () => {});
  expect(startsWith(m.nav_custos())!.getAttribute('aria-label')).toBe(`${m.nav_custos()}, ${m.drawer_cost_today({ valor: dollars(4.1) })}`);
  expect(startsWith(m.maquinas_titulo())!.getAttribute('aria-label')).toBe(`${m.maquinas_titulo()}, ${m.drawer_servers_online({ n: '1', total: '2' })}`);
});

it('o rodapé mostra quem entrou no Connect e abre a tela do Connect', () => {
  const foot = startsWith(m.connect_title())!;
  expect(foot.getAttribute('aria-label')).toBe(`${m.connect_title()}, Jefferson Felizardo, j@exemplo.com`);
  expect(foot.textContent).toContain('JF');
  act(() => foot.click());
  expect(nav.order).toEqual(['close', 'push:/connect']);
});

it('sem login no Connect, o rodapé convida a entrar', async () => {
  state.connect.account = null;
  await act(async () => root.render(createElement(DrawerMenu, { open: true, onClose, onDismiss, onOpenServers })));
  expect(startsWith(m.connect_title())!.getAttribute('aria-label')).toBe(`${m.connect_title()}, ${m.drawer_connect_sign_in()}`);
});
