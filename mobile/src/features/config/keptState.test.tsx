// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it } from 'vitest';
import type { Server } from '@hangar/core';
import { keptGet, keptKey, keptSet, keptTurn, serverScope, useKept, useKeptPage } from './keptState';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const b: Server = { id: 'b', label: 'VPS', baseUrl: 'https://b.test', token: 'tb' };

function Page({ server }: { server: Server }) {
  const k = useKeptPage('page', serverScope(server));
  const [text] = useKept(k('text'), '');
  const [list] = useKept<string[]>(k('list'), []);
  return createElement('p', null, `${text}|${list.join(',')}`);
}

async function render(server: Server) {
  const container = document.createElement('div');
  const root = createRoot(container);
  await act(async () => root.render(createElement(Page, { server })));
  return { container, root };
}

describe('keptState', () => {
  it('o valor escrito com a tela fechada aparece ao abrir; sem valor, o padrão (sem girar o render)', async () => {
    const first = await render(a);
    expect(first.container.textContent).toBe('|');
    await act(async () => first.root.unmount());
    keptSet(keptKey('page', serverScope(a), 'text'), 'pronto');
    keptSet<string[]>(keptKey('page', serverScope(a), 'list'), (prev) => [...prev, 'x'], []);
    const back = await render(a);
    expect(back.container.textContent).toBe('pronto|x');
    await act(async () => back.root.unmount());
  });

  it('trocar de servidor começa do zero e a resposta atrasada do anterior não escreve', async () => {
    const keyA = keptKey('page', serverScope(a), 'text');
    keptSet(keyA, 'de a');
    const first = await render(a);
    expect(first.container.textContent).toBe('de a|');
    await act(async () => first.root.render(createElement(Page, { server: b })));
    expect(first.container.textContent).toBe('|');
    keptSet(keyA, 'atrasada de a');
    expect(keptGet(keyA, 'nada')).toBe('nada');
    // Voltar para o primeiro também começa do zero.
    await act(async () => first.root.render(createElement(Page, { server: a })));
    expect(first.container.textContent).toBe('|');
    await act(async () => first.root.unmount());
  });

  it('a vez de um pedido antigo cai quando outro começa, mesmo de outra tela', () => {
    const key = keptKey('page', serverScope(a), 'turn');
    const older = keptTurn(key);
    expect(older()).toBe(true);
    const newer = keptTurn(key);
    expect(older()).toBe(false);
    expect(newer()).toBe(true);
  });
});
