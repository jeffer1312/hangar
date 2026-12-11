// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, vi } from 'vitest';
import type { ChatEvent } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useUnistyles } from 'react-native-unistyles';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('./UserBubble', () => ({
  UserBubble: ({ text }: { text: string }) => createElement('div', { 'data-testid': 'user-bubble' }, text),
}));
vi.mock('../stores/chat', () => ({
  chatStore: () => ({
    use: Object.assign((sel: (s: { queueBusy: boolean }) => unknown) => sel({ queueBusy: false }), {
      getState: () => ({ queueBusy: false }),
    }),
    discardQueued: vi.fn(),
    steerQueued: vi.fn(),
  }),
}));

import { QueuedBubble } from './QueuedBubble';

function renderNote(event: ChatEvent, problem?: string | null, headless = false) {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(QueuedBubble, {
    event,
    working: true,
    problem: problem ?? null,
    provider: 'claude',
    headless,
    sessionName: 's',
    serverId: 'srv',
  })));
  const note = [...container.querySelectorAll<HTMLSpanElement>('span')].find((el) => !el.closest('button')) ?? null;
  const text = note?.textContent ?? null;
  const color = note?.style.color ?? null;
  act(() => root.unmount());
  return { text, color };
}

function toRgb(hex: string): string {
  const probe = document.createElement('span');
  probe.style.color = hex;
  return probe.style.color;
}

describe('QueuedBubble', () => {
  const { theme } = useUnistyles();
  const muted = toRgb(theme.tokens.text.muted);
  const warning = toRgb(theme.tokens.status.warning);

  it('usa cor neutra para estados normais em trânsito no terminal (delivering e queued)', () => {
    const delivering = renderNote({ id: 'queued-1', kind: 'user_msg', text: 'oi', queued_delivered: true } as ChatEvent);
    expect(delivering.text).toBe(m.native_delivering());
    expect(delivering.color).toBe(muted);

    const queued = renderNote({ id: 'queued-2', kind: 'user_msg', text: 'oi', queued_delivered: false } as ChatEvent);
    expect(queued.text).toBe(m.native_queued());
    expect(queued.color).toBe(muted);

    const confirmed = renderNote({ id: 'queued-2c', kind: 'user_msg', text: 'oi', queued_delivered: true, queued_confirmed: true } as ChatEvent);
    expect(confirmed.text).toBeNull();
  });

  it('omite delivering em sessão sem terminal quando já entregue sem erro, mantendo queued e erros', () => {
    const delivered = renderNote({ id: 'queued-h1', kind: 'user_msg', text: 'oi', queued_delivered: true } as ChatEvent, null, true);
    expect(delivered.text).toBeNull();

    const waiting = renderNote({ id: 'queued-h2', kind: 'user_msg', text: 'oi', queued_delivered: false } as ChatEvent, null, true);
    expect(waiting.text).toBe(m.native_queued());
    expect(waiting.color).toBe(muted);

    const failed = renderNote({ id: 'queued-h3', kind: 'user_msg', text: 'oi', queued_delivered: true, desistiu: true } as ChatEvent, null, true);
    expect(failed.text).toContain(m.msg_nao_chegou_reenvie());
    expect(failed.color).toBe(warning);

    const hookError = renderNote({ id: 'queued-h4', kind: 'user_msg', text: 'oi', queued_delivered: true, hook_error: 'hook recusou' } as ChatEvent, null, true);
    expect(hookError.text).toContain('hook recusou');
    expect(hookError.color).toBe(warning);
  });

  it('mantém cor de alerta (status.warning) apenas para erros e bloqueios reais', () => {
    const desistiu = renderNote({ id: 'queued-3', kind: 'user_msg', text: 'oi', desistiu: true } as ChatEvent);
    expect(desistiu.text).toContain(m.msg_nao_chegou_reenvie());
    expect(desistiu.color).toBe(warning);

    const held = renderNote({ id: 'held:4', kind: 'user_msg', text: 'oi' } as ChatEvent);
    expect(held.text).toBe(m.native_delivery_failed());
    expect(held.color).toBe(warning);

    const hookError = renderNote({ id: 'queued-5', kind: 'user_msg', text: 'oi', hook_error: 'bloqueado pelo hook' } as ChatEvent);
    expect(hookError.text).toContain('bloqueado pelo hook');
    expect(hookError.color).toBe(warning);

    const unproved = renderNote(
      { id: 'queued-6', kind: 'user_msg', text: 'oi', queued_delivered: true } as ChatEvent,
      'terminal_input_delivery_unproved',
    );
    expect(unproved.text).toBe(m.native_delivery_unproved());
    expect(unproved.color).toBe(warning);

    const queueHeld = renderNote(
      { id: 'queued-7', kind: 'user_msg', text: 'oi', queued_delivered: false } as ChatEvent,
      'terminal_input_delivery_unproved',
    );
    expect(queueHeld.text).toBe(m.native_queue_held());
    expect(queueHeld.color).toBe(warning);

    const noSafe = renderNote(
      { id: 'queued-8', kind: 'user_msg', text: 'oi', queued_delivered: false } as ChatEvent,
      'terminal_input_no_safe_delivery',
    );
    expect(noSafe.text).toBe(m.native_no_safe_delivery());
    expect(noSafe.color).toBe(warning);
  });
});
