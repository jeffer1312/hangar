// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const api = vi.hoisted(() => ({ saved: 550 as number | null, sent: [] as unknown[] }));
const row = vi.hoisted(() => ({ serverId: 's1', name: 'sess', provider: 'claude', context: { used: 1, 'window': 1_000_000 } as object, engine: null as string | null }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(),
  getConfigForServer: async () => ({ campos: { auto_compact_thousands: { valor: api.saved } } }),
  patchConfigForServer: async (_: unknown, body: { auto_compact_thousands: number | null }) => {
    api.sent.push(body);
    return { campos: { auto_compact_thousands: { valor: body.auto_compact_thousands } } };
  } }));
vi.mock('../stores/sessions', () => ({ useSessions: (select: (s: { rows: object[] }) => unknown) => select({ rows: [row] }) }));
vi.mock('../stores/servers', () => {
  const state = { servers: [{ id: 's1', label: 'casa', baseUrl: 'http://10.0.0.1:8765', token: 'token' }] };
  return { useServers: Object.assign((select: (s: typeof state) => unknown) => select(state), { getState: () => state }) };
});
vi.mock('../features/config/Slider', () => ({ Slider: ({ onChange }: { onChange: (v: number) => void }) =>
  createElement('button', { 'aria-label': 'slider', onClick: () => onChange(800) }) }));

import { CompactedLine } from './CompactedLine';

const roots: Root[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) act(() => root.unmount());
  api.sent.length = 0;
  row.engine = null;
});

async function render() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  await act(async () => root.render(createElement(CompactedLine, { tokens: 518_590, serverId: 's1', sessionName: 'sess' })));
  const press = async (label: string) => {
    const target = container.querySelector<HTMLElement>(`[aria-label="${label}"]`) ?? [...container.querySelectorAll('button')].find((b) => b.textContent === label);
    await act(async () => { target!.click(); });
  };
  return { container, press };
}

describe('aviso de compactação automática', () => {
  it('diz o tamanho, abre o limite e grava o valor do slider', async () => {
    const { container, press } = await render();
    expect(container.textContent).toContain(m.notice_compacted_of({ at: m.compact_limit_tokens({ n: '519' }), total: m.compact_limit_million() }));
    await press(m.compact_limit_change_limit());
    expect(container.textContent).toContain(m.compact_limit_real({ at: m.compact_limit_tokens({ n: '517' }) }));
    await press('slider');
    await press(m.native_server_save());
    expect(api.sent).toEqual([{ auto_compact_thousands: 800 }]);
    expect(container.textContent).toContain(m.native_server_saved());
  });

  it('deixar o Claude escolher grava nulo', async () => {
    const { press } = await render();
    await press(m.compact_limit_change_limit());
    await press(m.compact_limit_let_claude());
    await press(m.native_server_save());
    expect(api.sent).toEqual([{ auto_compact_thousands: null }]);
  });

  it('sessão por motor não oferece mudar o limite', async () => {
    row.engine = 'deepseek';
    const { container } = await render();
    expect(container.textContent).not.toContain(m.compact_limit_change_limit());
  });
});
