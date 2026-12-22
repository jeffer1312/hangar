// @vitest-environment happy-dom
import { createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Server } from '@hangar/core';

const h = vi.hoisted(() => ({ settings: vi.fn(), places: vi.fn(), stats: vi.fn(), activity: vi.fn() }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  memorySettings: h.settings,
  memoryPlaces: h.places,
  memoryStats: h.stats,
  memoryActivity: h.activity,
}));
vi.mock('expo-router', async () => {
  const { useEffect } = await import('react');
  return { useFocusEffect: (run: () => void | (() => void)) => useEffect(run, [run]) };
});
vi.mock('../../stores/servers', () => ({ useServers: vi.fn() }));
vi.mock('../../ui/Toast', () => ({ toast: { erro: vi.fn() } }));

import { useMemoryPage } from './useMemoryPage';

const server: Server = { id: 's1', label: 'A', baseUrl: 'https://a.test', token: 't' };
let page!: ReturnType<typeof useMemoryPage>;
let activeRoot: Root | null = null;

function mount(element: ReturnType<typeof createElement>) {
  const container = document.createElement('div');
  activeRoot = createRoot(container);
  activeRoot.render(element);
  return container;
}

beforeEach(() => {
  h.settings.mockReset();
  h.places.mockReset();
  h.stats.mockReset();
  h.activity.mockReset();
});

afterEach(() => {
  activeRoot?.unmount();
  activeRoot = null;
});

function Probe() {
  page = useMemoryPage(server);
  return createElement('span', null, [page.config, page.places, page.stats, page.activity].map((b) => b.kind).join(' '));
}

it('ajuste que falha não deixa os blocos de dados carregando para sempre, e o "tentar de novo" deles relê tudo', async () => {
  h.settings.mockRejectedValueOnce(new Error('rede caiu'));
  h.places.mockResolvedValue({ projects: [] });
  h.stats.mockResolvedValue({});
  h.activity.mockResolvedValue({ items: [] });
  // As leituras encadeiam promessas: espera o texto da tela mudar, não um tempo.
  const container = mount(createElement(Probe));
  await vi.waitFor(() => expect(container.textContent).toBe('error error error error'));

  h.settings.mockResolvedValueOnce({ enabled: true });
  page.reloadData();
  await vi.waitFor(() => expect(container.textContent).toBe('ok ok ok ok'));
  expect(h.settings).toHaveBeenCalledTimes(2);
});

it('gravação confirmada entra e solta o "ocupado" mesmo com uma releitura no meio', async () => {
  // O campo `generation` marca de qual resposta veio o ajuste mostrado.
  h.settings.mockResolvedValueOnce({ enabled: true, generation: 1 });
  let confirm!: (config: unknown) => void;
  h.settings.mockReturnValueOnce(new Promise((resolve) => { confirm = resolve; }));
  h.settings.mockResolvedValueOnce({ enabled: true, generation: 2 });
  h.places.mockResolvedValue({ projects: [] });
  h.stats.mockResolvedValue({});
  h.activity.mockResolvedValue({ items: [] });
  function WriteProbe() {
    page = useMemoryPage(server);
    return createElement('span', null, `${page.busy ? 'busy' : 'idle'} ${page.config.kind === 'ok' ? page.config.data.generation : page.config.kind}`);
  }
  const container = mount(createElement(WriteProbe));
  await vi.waitFor(() => expect(container.textContent).toBe('idle 1'));

  const saved = page.change({ enabled: true, semantic: true });
  await vi.waitFor(() => expect(container.textContent).toBe('busy 1'));
  void page.load();
  await vi.waitFor(() => expect(container.textContent).toBe('busy 2'));

  confirm({ enabled: true, generation: 3 });
  expect(await saved).toBe(true);
  await vi.waitFor(() => expect(container.textContent).toBe('idle 3'));
});

it('trocar a busca entre palavras e sentido relê o estado dos lugares sem sair da tela', async () => {
  h.settings.mockResolvedValueOnce({ enabled: true, generation: 1, semantic: true });
  h.places.mockResolvedValueOnce({ projects: [], semantic: { state: 'suspended', indexed: 0, total: 10 } });
  h.stats.mockResolvedValue({});
  h.activity.mockResolvedValue({ items: [] });
  function SemanticProbe() {
    page = useMemoryPage(server);
    const state = page.places.kind === 'ok' ? page.places.data.semantic?.state ?? 'none' : page.places.kind;
    return createElement('span', null, state);
  }
  const container = mount(createElement(SemanticProbe));
  await vi.waitFor(() => expect(container.textContent).toBe('suspended'));

  h.settings.mockResolvedValueOnce({ enabled: true, generation: 1, semantic: false });
  h.places.mockResolvedValueOnce({ projects: [], semantic: { state: 'off', indexed: 0, total: 10 } });
  expect(await page.change({ enabled: true, semantic: false })).toBe(true);
  await vi.waitFor(() => expect(container.textContent).toBe('off'));

  h.settings.mockResolvedValueOnce({ enabled: true, generation: 1, semantic: true });
  h.places.mockResolvedValueOnce({ projects: [], semantic: { state: 'indexing', indexed: 2, total: 10 } });
  expect(await page.change({ enabled: true, semantic: true })).toBe(true);
  await vi.waitFor(() => expect(container.textContent).toBe('indexing'));
});

it('releitura durante a troca de modo não impede reler os lugares quando a gravação confirma', async () => {
  h.settings.mockResolvedValueOnce({ enabled: true, generation: 1, semantic: false });
  h.places.mockResolvedValueOnce({ projects: [], semantic: { state: 'off', indexed: 0, total: 10 } });
  h.stats.mockResolvedValue({});
  h.activity.mockResolvedValue({ items: [] });
  function RaceProbe() {
    page = useMemoryPage(server);
    const state = page.places.kind === 'ok' ? page.places.data.semantic?.state ?? 'none' : page.places.kind;
    const generation = page.config.kind === 'ok' ? page.config.data.generation : page.config.kind;
    return createElement('span', null, `${state} ${generation}`);
  }
  const container = mount(createElement(RaceProbe));
  await vi.waitFor(() => expect(container.textContent).toBe('off 1'));

  let confirm!: (config: unknown) => void;
  h.settings.mockReturnValueOnce(new Promise((resolve) => { confirm = resolve; }));
  const saved = page.change({ enabled: true, semantic: true });
  // A releitura lê o ajuste já gravado, mas os lugares de antes da gravação.
  h.settings.mockResolvedValueOnce({ enabled: true, generation: 2, semantic: true });
  h.places.mockResolvedValueOnce({ projects: [], semantic: { state: 'off', indexed: 0, total: 10 } });
  void page.load();
  await vi.waitFor(() => expect(container.textContent).toBe('off 2'));

  h.places.mockResolvedValueOnce({ projects: [], semantic: { state: 'indexing', indexed: 2, total: 10 } });
  confirm({ enabled: true, generation: 2, semantic: true });
  expect(await saved).toBe(true);
  await vi.waitFor(() => expect(container.textContent).toBe('indexing 2'));
});

const PLACES = ['places'] as const;

it('só lê os blocos pedidos, também ao religar a memória e ao trocar o modo de busca', async () => {
  h.settings.mockResolvedValueOnce({ enabled: false });
  h.places.mockResolvedValue({ projects: [] });
  function PlacesProbe() {
    page = useMemoryPage(server, PLACES);
    return createElement('span', null, `${page.config.kind} ${page.places.kind}`);
  }
  const container = mount(createElement(PlacesProbe));
  await vi.waitFor(() => expect(container.textContent).toBe('ok off'));

  h.settings.mockResolvedValueOnce({ enabled: true, semantic: false });
  expect(await page.change({ enabled: true })).toBe(true);
  await vi.waitFor(() => expect(container.textContent).toBe('ok ok'));

  h.settings.mockResolvedValueOnce({ enabled: true, semantic: true });
  expect(await page.change({ enabled: true, semantic: true })).toBe(true);
  // Uma leitura na entrada, uma ao religar e uma na troca do modo.
  expect(h.places).toHaveBeenCalledTimes(3);
  expect(h.stats).not.toHaveBeenCalled();
  expect(h.activity).not.toHaveBeenCalled();
});
