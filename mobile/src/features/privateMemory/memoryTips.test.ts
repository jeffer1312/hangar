import { expect, it, vi } from 'vitest';
import { MOBILE_TIPS, type MemoryConfig, type MemoryPlaces } from '@hangar/core';
import { MEMORY_ROUTES } from './memoryRoutes';
import { memoryTipIds, memoryTipPage } from './memoryTips';

const config = (semantic: boolean) => ({ enabled: true, semantic }) as MemoryConfig;
const places = (team_supported: boolean) => ({ team_supported }) as MemoryPlaces;

it('começa por Notas, passa pela tela empilhada e só cita peça que existe neste servidor', () => {
  const all = memoryTipIds({ config: config(true), places: places(true), canSync: true });
  expect(all).toEqual(['memory-team', 'memory-semantic', 'memory-first-prompt', 'memory-habits', 'memory-sync']);
  expect(all.every((id) => MOBILE_TIPS.some((tip) => tip.id === id))).toBe(true);
  expect(memoryTipIds({ config: config(false), places: places(false), canSync: false })).toEqual(['memory-semantic', 'memory-habits']);
  const each = (each_message: boolean) => memoryTipIds({ config: { ...config(true), each_message }, places: null, canSync: false });
  expect(each(false)).toEqual(['memory-semantic', 'memory-each-message', 'memory-first-prompt', 'memory-habits']);
  expect(each(true)).toEqual(['memory-semantic', 'memory-each-message', 'memory-habits']);
  expect(memoryTipIds({ config: null, places: null, canSync: false })).toEqual([]);
});

it('troca de aba, empilha a tela da dica e volta dela para a aba', () => {
  const router = { push: vi.fn(), navigate: vi.fn(), dismissTo: vi.fn() };
  const page = memoryTipPage(['memory-team', 'memory-semantic', 'memory-first-prompt', 'memory-habits', 'memory-sync'], router);
  page.open('memory-team', MEMORY_ROUTES.notes);
  expect(router.navigate).not.toHaveBeenCalled();
  page.open('memory-semantic', MEMORY_ROUTES.notes);
  expect(router.navigate).toHaveBeenCalledWith(MEMORY_ROUTES.settings);
  page.open('memory-first-prompt', MEMORY_ROUTES.settings);
  expect(router.push).toHaveBeenCalledWith(MEMORY_ROUTES.search);
  page.open('memory-sync', MEMORY_ROUTES.search);
  expect(router.dismissTo).toHaveBeenCalledWith(MEMORY_ROUTES.settings);
  expect(page.owns(MEMORY_ROUTES.dream)).toBe(false);
  expect(page.owns(MEMORY_ROUTES.search)).toBe(true);
});
