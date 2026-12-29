// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, expect, it, vi } from 'vitest';
import type { AggSession } from '@hangar/core';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ui = vi.hoisted(() => ({ reduced: false }));
vi.mock('react-native-reanimated', async (original) => ({ ...await original<object>(), useReducedMotion: () => ui.reduced }));

vi.mock('../../ui/ProviderGlyph', async () => {
  const { createElement } = await import('react');
  return { ProviderGlyph: ({ provider, color }: { provider: string; color?: string }) => createElement('span', { 'data-glyph': provider, 'data-color': color ?? '' }) };
});

import { Animated } from 'react-native';
import { SessionAvatar } from './SessionAvatar';
import { BotMark } from '../../ui/BotMark';
import { ScrollWatch } from '../../ui/onScreen';
import { WorkingMarkPaused } from '../../ui/WorkingMark';

const loops = { start: vi.fn(), stop: vi.fn(), reset: vi.fn() };
const timing = vi.spyOn(Animated, 'timing');
const loop = vi.spyOn(Animated, 'loop').mockImplementation(() => loops);
/** O progresso do ciclo desta duração, na última vez em que ele começou. */
const started = (duration: number) => timing.mock.calls.findLast(([, config]) => config.duration === duration);

let root: ReturnType<typeof createRoot> | null = null;
let container: HTMLDivElement;
const session: AggSession = { name: 'api', provider: 'claude', state: 'working', last_activity: 0, serverId: 's1', serverLabel: 'casa', serverColor: '#00f' };
function render(paused = false, state = session.state, extra: Partial<AggSession> & { helper?: string } = {}) {
  if (!root) {
    container = document.createElement('div');
    root = createRoot(container);
  }
  act(() => root!.render(createElement(WorkingMarkPaused.Provider, { value: paused }, createElement(SessionAvatar, { session: { ...session, ...extra, state } }))));
}
afterEach(() => {
  act(() => root?.unmount());
  root = null;
  ui.reduced = false;
  delete measurable.measureInWindow;
  vi.useRealTimers();
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

const measurable = HTMLElement.prototype as HTMLElement & {
  measureInWindow?: (cb: (x: number, y: number, w: number, h: number) => void) => void;
};
/** O robô sozinho numa lista que rola: `at` é a altura dele na janela. */
function renderBot(paused = false) {
  const place = { at: 100 };
  const measure = vi.fn((cb: (x: number, y: number, w: number, h: number) => void) => cb(0, place.at, 14, 14));
  measurable.measureInWindow = measure;
  const checks = new Set<() => void>();
  const subscribe = (check: () => void) => { checks.add(check); return () => { checks.delete(check); }; };
  container = document.createElement('div');
  root = createRoot(container);
  act(() => root!.render(createElement(WorkingMarkPaused.Provider, { value: paused },
    createElement(ScrollWatch.Provider, { value: { subscribe } }, createElement(BotMark, { color: '#fff' })))));
  return { place, measure, checks, scroll: (at: number) => act(() => { place.at = at; checks.forEach((check) => check()); }) };
}

it('trabalhando respira em 1,6 s e orbita em 1,4 s no lado nativo, sem quadro JS nem transform no SVG', () => {
  const raf = vi.fn();
  vi.stubGlobal('requestAnimationFrame', raf);
  render();
  expect(loop).toHaveBeenCalledTimes(2);
  for (const duration of [1600, 1400]) expect(started(duration)![1]).toMatchObject({ toValue: 1, useNativeDriver: true });
  expect(container.querySelector('svg[transform], path[transform]')).toBeNull();
  expect(raf).not.toHaveBeenCalled();
});

it('fora da tela ou com gaveta fechada para os ciclos, e retoma ao abrir', () => {
  render(true);
  expect(loop).not.toHaveBeenCalled();
  render(false);
  expect(loops.start).toHaveBeenCalledTimes(2);
  render(true);
  expect(loops.stop).toHaveBeenCalledTimes(2);
  render(false);
  expect(loops.start).toHaveBeenCalledTimes(4);
  act(() => root!.unmount());
  root = null;
  expect(loops.stop).toHaveBeenCalledTimes(4);
});

it('retoma do ponto em que parou, sem salto', () => {
  render();
  // O lado nativo segue contando depois da primeira volta.
  (started(1400)![0] as Animated.Value).setValue(1.25);
  render(true);
  render(false);
  expect(started(1400)![1].toValue).toBe(1.25);
  expect(started(1600)![1].toValue).toBe(1);
});

it('Reduzir Movimento deixa o ponto no topo sem pulsar nem girar', () => {
  ui.reduced = true;
  render();
  expect(loop).not.toHaveBeenCalled();
  expect(container.querySelector<HTMLElement>('[testid="session-avatar-glow"]')!.parentElement!.style.opacity).toBe('0.2');
});

it('mudar de trabalhando para pronta para os ciclos', () => {
  render();
  render(false, 'idle');
  expect(loops.stop).toHaveBeenCalledTimes(2);
  expect(loops.start).toHaveBeenCalledTimes(2);
});

it('filha de outro agente trabalhando põe o logo dela no lugar do certo; subagente do próprio agente fica no robô', () => {
  const badge = () => container.querySelector('[testid="session-avatar-subagents"]');
  render(false, 'idle', { helper: 'antigravity' });
  expect(badge()!.querySelector('[data-glyph="antigravity"]')).not.toBeNull();
  expect(container.querySelector('[testid="session-avatar-badge"]')).toBeNull();
  expect(container.querySelector('[testid="session-avatar-subagents-ring"]')).not.toBeNull();
  render(false, 'idle', { helper: 'antigravity', subagents_running: 1 });
  expect(badge()!.querySelector('[data-glyph]')).toBeNull();
});

it('logo da OpenAI pinta na cor do texto do tema, não em branco fixo', () => {
  render(false, 'idle', { provider: 'codex' });
  expect(container.querySelector('[data-glyph="codex"]')?.getAttribute('data-color')).toBe('#000');
});

it('a opacidade anima numa view sem sombra; fundo e sombra ficam na view parada de dentro', () => {
  render();
  const fill = container.querySelector<HTMLElement>('[testid="session-avatar-glow"]')!;
  const animated = fill.parentElement!;
  expect(fill.style.boxShadow).toBeTruthy();
  expect(fill.style.backgroundColor).toBeTruthy();
  expect(fill.style.opacity).toBeFalsy();
  expect(animated.style.opacity).toBe('0.12');
  expect(animated.style.boxShadow).toBeFalsy();
  expect(animated.style.backgroundColor).toBeFalsy();
});

it('o robô para ao sair da tela e volta de onde parou, rolando ou sozinho', () => {
  vi.useFakeTimers();
  const { place, scroll } = renderBot();
  expect(started(1200)![1]).toMatchObject({ toValue: 1, useNativeDriver: true });
  (started(1200)![0] as Animated.Value).setValue(0.5);
  scroll(5000);
  expect(loops.stop).toHaveBeenCalledTimes(1);
  expect(loops.start).toHaveBeenCalledTimes(1);
  scroll(100);
  expect(loops.start).toHaveBeenCalledTimes(2);
  expect(started(1200)![1].toValue).toBe(1.5);
  scroll(5000);
  // A lista mudou de ordem: ele volta à vista sem rolagem.
  place.at = 100;
  act(() => { vi.advanceTimersByTime(1000); });
  expect(loops.start).toHaveBeenCalledTimes(3);
  expect(vi.getTimerCount()).toBe(0);
});

it.each(['movimento reduzido', 'tela coberta'])('com %s o robô não anima, não mede nem agenda conferência', (why) => {
  vi.useFakeTimers();
  ui.reduced = why === 'movimento reduzido';
  const { measure, checks } = renderBot(why === 'tela coberta');
  expect(loop).not.toHaveBeenCalled();
  expect(measure).not.toHaveBeenCalled();
  expect(checks.size).toBe(0);
  expect(vi.getTimerCount()).toBe(0);
});
