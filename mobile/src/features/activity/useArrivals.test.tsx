// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, expect, it } from 'vitest';
import { useArrivals } from './useArrivals';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let root: Root | undefined;
afterEach(() => { act(() => root?.unmount()); root = undefined; });

function mount() {
  let arrived: string[] = [];
  function Probe(props: { session: string; running: string[]; ended: string[] }) {
    arrived = [...useArrivals(props.session, props.running, props.ended)];
    return null;
  }
  root = createRoot(document.createElement('div'));
  return (session: string, running: string[], ended: string[]) => {
    act(() => root!.render(createElement(Probe, { session, running, ended })));
    return arrived;
  };
}

it('só chega com movimento quem terminou com a lista à vista', () => {
  const pass = mount();
  expect(pass('a', ['one', 'two'], ['old'])).toEqual([]);
  expect(pass('a', ['two'], ['one', 'old'])).toEqual(['one']);
  // Sumiu dos que rodam sem terminar: não chegou a lugar nenhum.
  expect(pass('a', [], ['one', 'old'])).toEqual(['one']);
});

it('trocar de sessão não anima os terminados da outra', () => {
  const pass = mount();
  pass('a', ['one'], []);
  expect(pass('b', [], ['one'])).toEqual([]);
});
