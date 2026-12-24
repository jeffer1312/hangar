// @vitest-environment happy-dom
import { act, createElement, createRef, type ComponentProps } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { MessageRail, ownMessageLabel, placeOf, type MessageRailHandle, type OwnMessage } from './MessageRail';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('../ui/Icon', () => ({ Icon: () => null }));

const GAP = 12;
const own = (id: string, index: number): OwnMessage => ({ id, index, at: null, text: id });
const messages = [own('first', 0), own('second', 4), own('third', 9)];
let root: Root;
let container: HTMLElement;

beforeEach(() => {
  vi.useFakeTimers();
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(() => {
  act(() => root.unmount());
  vi.useRealTimers();
});

function setup(patch: Partial<ComponentProps<typeof MessageRail>> = {}) {
  const ref = createRef<MessageRailHandle>();
  const onJump = vi.fn(), onLoadOlder = vi.fn();
  // Topo de cada linha na tela: a leitura está na resposta à segunda mensagem.
  const tops: Record<number, number> = { 0: -900, 4: -100, 9: 700 };
  const base = { messages, hasOlder: false, olderLoading: false, olderFailed: false, bottomInset: 0, gap: GAP,
    measure: () => (index: number) => tops[index], onJump, onLoadOlder };
  const draw = (next: Partial<ComponentProps<typeof MessageRail>> = {}) => act(() => root.render(createElement(MessageRail, { ...base, ...patch, ...next, ref })));
  draw();
  const press = (label: string) => act(() => container.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!.click());
  return { ref, onJump, onLoadOlder, draw, press, scroll: () => act(() => ref.current!.scrolled()), leave: () => act(() => ref.current!.stopWaiting()) };
}
const rail = () => container.querySelector('[data-testid="message-rail"], [testid="message-rail"]');

it('só aparece com a rolagem e some depois de parar', () => {
  const { scroll } = setup();
  expect(rail()).toBeNull();
  scroll();
  expect(rail()).not.toBeNull();
  act(() => { vi.advanceTimersByTime(2_000); });
  expect(rail()).toBeNull();
});

it('as setas vão para o começo da mensagem lida, para as anteriores e para as próximas, uma por toque', () => {
  const { scroll, press, onJump } = setup();
  scroll();
  press(m.mobile_rail_previous());
  press(m.mobile_rail_previous());
  press(m.mobile_rail_next());
  press(m.mobile_rail_next());
  expect(onJump.mock.calls.map(([id]) => id)).toEqual(['second', 'first', 'second', 'third']);
});

it('sem mensagem anterior carregada, busca a parte antiga até achar uma e só então vai até ela', () => {
  vi.stubGlobal('requestAnimationFrame', (run: FrameRequestCallback) => { run(0); return 0; });
  try {
    const start = { messages: [messages[1]], measure: () => () => GAP, hasOlder: true };
    const { scroll, press, onJump, onLoadOlder, draw } = setup(start);
    scroll();
    press(m.mobile_rail_previous());
    expect(onLoadOlder).toHaveBeenCalled();
    expect(onJump).not.toHaveBeenCalled();
    draw({ ...start, olderLoading: true });
    onLoadOlder.mockClear();
    // O impulso que ainda anda não desiste da busca.
    scroll();
    // Esta página não tinha mensagem da pessoa: pede a seguinte.
    draw(start);
    expect(onLoadOlder).toHaveBeenCalledTimes(1);
    draw({ ...start, olderLoading: true });
    draw({ ...start, messages: [messages[0], messages[1]] });
    expect(onJump).toHaveBeenCalledExactlyOnceWith('first');
  } finally {
    vi.unstubAllGlobals();
  }
});

it('ir para outro lugar da conversa desiste da mensagem que ainda vem', () => {
  const start = { messages: [messages[1]], measure: () => () => GAP, hasOlder: true };
  const { scroll, press, leave, onJump, draw } = setup(start);
  scroll();
  press(m.mobile_rail_previous());
  draw({ ...start, olderLoading: true });
  leave();
  draw({ ...start, messages: [messages[0], messages[1]] });
  act(() => { vi.runOnlyPendingTimers(); });
  expect(onJump).not.toHaveBeenCalled();
});

it('conversa curta não ganha marcas', () => {
  const { scroll } = setup({ messages: [messages[0]] });
  scroll();
  expect(container.textContent).toBe('');
  expect(rail()).toBeNull();
});

it('diz em que mensagem a leitura está', () => {
  const at = (...tops: number[]) => placeOf(messages, (index) => tops[messages.findIndex((message) => message.index === index)], GAP);
  expect(at(100, 300, 900)).toEqual({ current: -1, exact: false });
  expect(at(-400, GAP, 300)).toEqual({ current: 1, exact: true });
  expect(at(-900, -400, -20)).toEqual({ current: 2, exact: false });
});

it('o balão traz o começo do texto numa linha, e o envio só com arquivo diz anexo', () => {
  expect(ownMessageLabel('  olha\n\nisso  ')).toBe('olha isso');
  expect(ownMessageLabel('')).toBe(m.mobile_rail_attachment());
  expect(ownMessageLabel('<realtime_delegation><input>roda o check</input></realtime_delegation>')).toBe('roda o check');
});
