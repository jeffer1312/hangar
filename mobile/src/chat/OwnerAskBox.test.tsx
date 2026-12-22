// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({
  server: { id: 'srv', label: 'Casa', baseUrl: 'https://srv.test', token: 't' },
  row: { serverId: 'srv', name: 'sess', owner_ask: null as { reason: string; at: number; replies?: string[] } | null },
  dismiss: vi.fn(), reply: vi.fn(), toast: { ok: vi.fn(), erro: vi.fn() },
}));
vi.mock('../stores/servers', () => ({ useServers: { getState: () => ({ servers: [h.server] }) } }));
vi.mock('../stores/sessions', () => ({ useSessions: (pick: (s: { rows: unknown[] }) => unknown) => pick({ rows: [h.row] }) }));
vi.mock('../ui/Toast', () => ({ toast: h.toast }));
vi.mock('../ui/Icon', () => ({ Icon: () => null }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), dismissOwnerAsk: h.dismiss }));

const { OwnerAskBox } = await import('./OwnerAskBox');

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  vi.clearAllMocks();
  h.row.owner_ask = { reason: 'Posso encerrar os dois?', at: 1, replies: ['Não encerra', 'Pode encerrar'] };
  h.dismiss.mockResolvedValue(undefined);
  h.reply.mockResolvedValue(true);
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const render = (disabled = false) => act(() => root.render(createElement(OwnerAskBox, { serverId: 'srv', name: 'sess', disabled, onReply: h.reply })));
const button = (text: string) => [...host.querySelectorAll<HTMLButtonElement>('button')]
  .find((b) => b.textContent === text || b.getAttribute('aria-label') === text)!;

it('mostra a pergunta e manda uma vez a resposta pronta que a pessoa tocou', async () => {
  render();
  expect(host.textContent).toContain('Posso encerrar os dois?');
  await act(async () => button('Pode encerrar').click());
  await act(async () => button('Não encerra').click());
  expect(h.reply).toHaveBeenCalledExactlyOnceWith('Pode encerrar');
});

it('sem pedido aberto, nada aparece', () => {
  h.row.owner_ask = null;
  render();
  expect(host.textContent).toBe('');
});

it('o X dispensa o pedido no servidor, e a falha aparece', async () => {
  h.dismiss.mockRejectedValue(new Error('sem rede'));
  render();
  await act(async () => button(m.owner_ask_dismiss()).click());
  expect(h.dismiss).toHaveBeenCalledExactlyOnceWith(h.server, 'sess', 1);
  expect(h.toast.erro).toHaveBeenCalledWith(m.owner_ask_dismiss_failed({ n: 'sem rede' }));
});

it('com um envio em curso, a resposta pronta não sai', async () => {
  render(true);
  await act(async () => button('Pode encerrar').click());
  expect(h.reply).not.toHaveBeenCalled();
});
