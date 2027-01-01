// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('react-native-reanimated', async (original) => (await import('../mainMachine/motion.nativeSetup')).withMotion(await original<object>()));

import { moving } from '../mainMachine/motion.nativeSetup';
import { frameAt, NewChatMenusAnimation } from './NewChatMenusAnimation';

const proto = HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown };
let container: HTMLDivElement;
let unmount: () => void;
async function render() {
  container = document.createElement('div');
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  await act(async () => root.render(createElement(NewChatMenusAnimation, { width: 300 })));
}
const text = () => container.textContent ?? '';
const pass = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

beforeEach(() => {
  vi.useFakeTimers();
  proto.measureInWindow = (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 300, 240);
});
afterEach(() => { unmount(); delete proto.measureInWindow; moving.on = false; vi.useRealTimers(); });

it('movimento reduzido para na cópia já escolhida, com a branch de onde ela parte', async () => {
  await render();
  await pass(10_000);
  expect(text()).toContain(m.new_chat_where_copy_body());
  expect(text()).toContain(m.news_branch_sample_main());
});

it('em movimento, mostra a cópia, abre as duas pastas e recomeça, sem nada que se toque', async () => {
  moving.on = true;
  await render();
  await pass(500);
  expect(text()).toContain(m.new_chat_where_here_body());
  await pass(1_500);
  expect(text()).toContain(m.new_chat_where_copy_body());
  await pass(3_000);
  expect(text()).toContain(m.new_chat_folder_title());
  expect(text()).not.toContain(m.new_chat_news_sample_clients());
  await pass(1_000);
  expect(text()).toContain(m.new_chat_news_sample_clients());
  expect(text()).not.toContain(m.new_chat_news_sample_store());
  await pass(1_200);
  expect(text()).toContain(m.new_chat_news_sample_store());
  expect(container.querySelectorAll('button')).toHaveLength(0);
  await pass(1_600);
  expect(text()).toContain(m.new_chat_where_here_body());
});

it('cada palco só sai depois do último passo dele', () => {
  expect([0, 2, 4.2, 4.5, 5.6, 7, 8.2].map(frameAt)).toEqual([
    { scene: 'copy', copied: false, opened: 0, leaving: false }, { scene: 'copy', copied: true, opened: 0, leaving: false },
    { scene: 'copy', copied: true, opened: 0, leaving: true }, { scene: 'folder', copied: true, opened: 0, leaving: false },
    { scene: 'folder', copied: true, opened: 1, leaving: false }, { scene: 'folder', copied: true, opened: 2, leaving: false },
    { scene: 'folder', copied: true, opened: 2, leaving: true },
  ]);
});
