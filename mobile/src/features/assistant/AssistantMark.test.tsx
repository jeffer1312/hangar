// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, expect, it, vi } from 'vitest';
import { Animated } from 'react-native';
import { AssistantMark } from './AssistantMark';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('react-native-reanimated', async (original) => ({ ...await original<object>(), useReducedMotion: () => false }));

const loops = { start: vi.fn(), stop: vi.fn(), reset: vi.fn() };
vi.spyOn(Animated, 'loop').mockImplementation(() => loops);
afterEach(() => vi.clearAllMocks());

it('parado respira no lado nativo; coberto ou trabalhando, a respiração para', () => {
  const root = createRoot(document.createElement('div'));
  const show = (props: { active?: boolean; running?: boolean }) => act(() => root.render(createElement(AssistantMark, { size: 22, color: '#fff', ...props })));
  show({ active: true });
  expect(loops.start).toHaveBeenCalledTimes(1);
  show({ active: false });
  expect(loops.stop).toHaveBeenCalledTimes(1);
  show({ active: true });
  expect(loops.start).toHaveBeenCalledTimes(2);
  show({ active: true, running: true });
  expect(loops.stop).toHaveBeenCalledTimes(2);
  expect(loops.start).toHaveBeenCalledTimes(2);
  act(() => root.unmount());
});
