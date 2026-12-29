// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import type { TaskCard } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('react-native', async (original) => ({
  ...await original<object>(),
  Pressable: ({ onPress, onLongPress, accessibilityLabel, accessibilityState, children }: {
    onPress?: () => void; onLongPress?: () => void; accessibilityLabel?: string; accessibilityState?: { expanded?: boolean }; children: ReactNode;
  }) => createElement('button', { onClick: onPress, onContextMenu: onLongPress, 'aria-label': accessibilityLabel, 'aria-expanded': accessibilityState?.expanded }, children),
}));
vi.mock('./BubbleActions', () => ({ BubbleActions: ({ text }: { text: string }) => createElement('output', null, text) }));
vi.mock('./AssistantBubble', () => ({ mkMutedMarkdownStyle: () => ({ paragraph: {} }) }));
vi.mock('./openTextLink', () => ({ onMarkdownLinkPress: vi.fn() }));
vi.mock('react-native-enriched-markdown', () => ({
  EnrichedMarkdownText: ({ markdown }: { markdown: string }) => createElement('pre', null, markdown),
}));

import { TaskCardBubble } from './TaskCardBubble';

const card: TaskCard = { task_id: 't1', name: 'Painel de vídeos', source: 'webhook', step: 'Fazer o vídeo', title: 'Qual a diferença', sent_at: 1_798_545_600 };

async function mount(shown: TaskCard) {
  const host = document.createElement('div');
  const root = createRoot(host);
  await act(async () => root.render(createElement(TaskCardBubble, { card: shown, text: 'Chave: `•••`' })));
  return { host, root, head: host.querySelector('button')! };
}

it('fechado mostra nome, etapa e título; o toque abre o pedido e o fecha', async () => {
  const { host, root, head } = await mount(card);
  for (const text of [card.name, card.step!, card.title]) expect(host.textContent).toContain(text);
  expect(host.querySelector('pre')).toBeNull();
  expect(head.getAttribute('aria-label')).toContain(m.task_card_details_aria({ name: card.name, title: card.title }));
  expect(head.getAttribute('aria-expanded')).toBe('false');
  await act(async () => head.click());
  expect(host.querySelector('pre')?.textContent).toBe('Chave: `•••`');
  expect(head.getAttribute('aria-expanded')).toBe('true');
  await act(async () => head.click());
  expect(host.querySelector('pre')).toBeNull();
  act(() => root.unmount());
});

it('sem etapa mostra quando a tarefa roda, e o toque longo oferece copiar o texto', async () => {
  const { host, root, head } = await mount({ ...card, source: 'schedule', step: null, schedule: { kind: 'interval', minutes: 60 } });
  expect(host.textContent).toContain(m.task_card_every_hour());
  await act(async () => { head.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true })); });
  expect(host.querySelector('output')?.textContent).toBe('Chave: `•••`');
  act(() => root.unmount());
});
