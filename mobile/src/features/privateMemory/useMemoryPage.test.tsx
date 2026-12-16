// @vitest-environment happy-dom
import { createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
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

function Probe() {
  page = useMemoryPage(server);
  return createElement('span', null, [page.config, page.places, page.stats, page.activity].map((b) => b.kind).join(' '));
}

it('ajuste que falha não deixa os blocos de dados carregando para sempre, e o "tentar de novo" deles relê tudo', async () => {
  h.settings.mockRejectedValueOnce(new Error('rede caiu'));
  h.places.mockResolvedValue({ projects: [] });
  h.stats.mockResolvedValue({});
  h.activity.mockResolvedValue({ items: [] });
  const container = document.createElement('div');
  const root = createRoot(container);
  // As leituras encadeiam promessas: espera o texto da tela mudar, não um tempo.
  root.render(createElement(Probe));
  await vi.waitFor(() => expect(container.textContent).toBe('error error error error'));

  h.settings.mockResolvedValueOnce({ enabled: true });
  page.reloadData();
  await vi.waitFor(() => expect(container.textContent).toBe('ok ok ok ok'));
  expect(h.settings).toHaveBeenCalledTimes(2);
  root.unmount();
});
