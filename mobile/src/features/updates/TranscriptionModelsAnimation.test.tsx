// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

const motion = vi.hoisted(() => ({ reduced: true }));
vi.mock('expo-router', () => ({ useIsFocused: () => true, useFocusEffect: () => {} }));
vi.mock('react-native-reanimated', async (original) => ({ ...(await original<object>()), useReducedMotion: () => motion.reduced }));
vi.mock('../../stores/servers', () => ({ useServers: () => null }));
vi.mock('../config/Pagina', () => ({ Pagina: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { TranscriptionModelsAnimation } = await import('./TranscriptionModelsAnimation');

const proto = HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown };
let container: HTMLDivElement;
let unmount: () => void;
const render = () => {
  container = document.createElement('div');
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  act(() => root.render(createElement(TranscriptionModelsAnimation, { width: 340 })));
};
// As linhas têm preço no rótulo; as opções de ordem não.
const rows = () => [...container.querySelectorAll('[role="radio"]')].filter((el) => el.getAttribute('aria-label')!.includes('US$'));
const first = () => [rows()[0].getAttribute('aria-label')!.split(',')[0], rows()[0].getAttribute('aria-checked')];

beforeEach(() => {
  vi.useFakeTimers();
  proto.measureInWindow = (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);
});
afterEach(() => { unmount(); delete proto.measureInWindow; vi.useRealTimers(); });

it('movimento reduzido mostra o fim: o mais rápido primeiro e marcado', () => {
  motion.reduced = true;
  render();
  expect(first()).toEqual(['Cohere Transcribe 2', 'true']);
  expect(container.textContent).not.toContain(m.transcription_models_unmeasured());
});

it('em movimento, começa por preço e sem medida, mede e termina no mais rápido', () => {
  motion.reduced = false;
  render();
  expect(first()).toEqual(['Whisper Large V3 Turbo', 'true']);
  expect(rows().every((el) => el.getAttribute('aria-label')!.includes(m.transcription_models_unmeasured()))).toBe(true);
  act(() => { vi.advanceTimersByTime(1000); });
  expect(container.textContent).toContain(m.transcription_models_measuring_progress({ n: 1, total: 4 }));
  act(() => { vi.advanceTimersByTime(3800); });
  expect(first()).toEqual(['Cohere Transcribe 2', 'true']);
});
