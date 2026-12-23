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

const send = () => button(`${m.pergunta_enviar()}: Pode encerrar`);

it('mostra só a resposta sugerida, a última, e a manda uma vez', async () => {
  render();
  expect(host.textContent).toContain('Pode encerrar');
  expect(host.textContent).not.toMatch(/Posso encerrar os dois|Não encerra/);
  await act(async () => send().click());
  await act(async () => send().click());
  expect(h.reply).toHaveBeenCalledExactlyOnceWith('Pode encerrar');
});

it.each([null, { reason: 'Qual caminho? A) Mesclar B) Esperar', at: 1 }])('sem pedido ou sem sugestão, nada aparece', (ask) => {
  h.row.owner_ask = ask;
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
  await act(async () => send().click());
  expect(h.reply).not.toHaveBeenCalled();
});
