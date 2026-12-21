// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ZapCall } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { LiveCallStrip } from './LiveCallStrip';

const start = '2026-12-21T14:00:00Z';
const call: ZapCall = { contact: '5521991234567@s.whatsapp.net', name: 'Piterson', started_at: start, voice: 'gemini', mode: 'message' };
const detail = (time: string) =>
  m.whatsapp_agent_call_live_detail({ time, voice: m.whatsapp_agent_call_gemini(), mode: m.whatsapp_agent_call_live_message() });

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(Date.parse(start) + 133_000);
});
afterEach(() => { vi.useRealTimers(); });

async function mount(props: Parameters<typeof LiveCallStrip>[0]) {
  const container = document.createElement('div');
  const root = createRoot(container);
  await act(async () => root.render(createElement(LiveCallStrip, props)));
  return { container, root };
}

describe('LiveCallStrip', () => {
  it('no ar, diz com quem, o relógio anda a cada segundo e o Desligar chama o servidor', async () => {
    const onHangUp = vi.fn();
    const { container, root } = await mount({ call, busy: false, onHangUp });
    try {
      expect(container.textContent).toContain(m.whatsapp_agent_call_live({ name: 'Piterson' }));
      expect(container.textContent).toContain(detail('02:13'));
      await act(async () => { vi.advanceTimersByTime(1_000); });
      expect(container.textContent).toContain(detail('02:14'));
      const hangUp = container.querySelector<HTMLButtonElement>(`button[aria-label="${m.whatsapp_agent_call_hang_up()}"]`);
      await act(async () => { hangUp?.click(); });
      expect(onHangUp).toHaveBeenCalledTimes(1);
    } finally { await act(async () => root.unmount()); }
  });

  it('desligando, o botão espera; quando a ligação acaba, a faixa some', async () => {
    const { container, root } = await mount({ call, busy: true, onHangUp: vi.fn() });
    try {
      const hangUp = container.querySelector<HTMLButtonElement>(`button[aria-label="${m.whatsapp_agent_call_hang_up()}"]`);
      expect(hangUp?.disabled).toBe(true);
      await act(async () => root.render(createElement(LiveCallStrip, { call: null, busy: false, onHangUp: vi.fn() })));
      expect(container.textContent).toBe('');
    } finally { await act(async () => root.unmount()); }
  });
});
