// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const api = vi.hoisted(() => ({ saved: 550 as number | null, sent: [] as unknown[] }));
const native = vi.hoisted(() => ({ change: (_: number) => {} }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(),
  getConfigForServer: async () => ({ campos: { auto_compact_thousands: { valor: api.saved } } }),
  patchConfigForServer: async (_: unknown, body: { auto_compact_thousands: number | null }) => {
    api.sent.push(body);
    return { campos: { auto_compact_thousands: { valor: body.auto_compact_thousands } } };
  } }));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {} }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, set: () => {}, remove: () => {} }) }));
vi.mock('@react-native-community/slider', () => ({ default: ({ onValueChange }: { onValueChange: (v: number) => void }) => {
  native.change = onValueChange;
  return null;
} }));

import type { AggSession } from '@hangar/core';
import { useServers } from '../stores/servers';
import { useSessions } from '../stores/sessions';
import { CompactedLine } from './CompactedLine';

const row: AggSession = {
  name: 'sess', serverId: 's1', serverLabel: 'casa', serverColor: '#999', state: 'idle', provider: 'claude', context: { used: 1, 'window': 1_000_000 },
};
beforeEach(() => {
  useServers.setState({ servers: [{ id: 's1', label: 'casa', baseUrl: 'http://10.0.0.1:8765', token: 'token' }] });
  useSessions.setState({ rows: [row] });
});
const roots: Root[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) act(() => root.unmount());
  api.sent.length = 0;
  useServers.setState({ servers: [] });
  useSessions.setState({ rows: [] });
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
    await act(async () => native.change(800));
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
    useSessions.setState({ rows: [{ ...row, engine: 'deepseek' }] });
    const { container } = await render();
    expect(container.textContent).not.toContain(m.compact_limit_change_limit());
  });
});
