import { beforeEach, expect, it } from 'vitest';
import type { AssistantPending } from '@hangar/core';
import { applyAssistantEvent, mergeAssistantPendings, ownerOpenCards, useAssistantLive, useAssistantSnapshot } from './model';

beforeEach(() => useAssistantLive.setState({ byServer: {} }));

it('evento assistant guarda cartões, conta mudanças e ignora frame torto', () => {
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 2 }));
  applyAssistantEvent('casa', '{torto');
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 1 }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1, running: false, pendingsRev: 0 });
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 1, running: true }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1, running: true, pendingsRev: 0 });
  // Só as pendências mudaram: o evento conta, para a conversa reler as pendências.
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 1, running: true, open_pendings: 3, pendings_rev: 7 }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1, running: true, pendingsRev: 7 });
});

it('a contagem do botão é só a da dona, não a soma das máquinas', () => {
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 1 }));
  applyAssistantEvent('trabalho', JSON.stringify({ messages_changed: false, open_cards: 3 }));
  const { byServer } = useAssistantLive.getState();
  expect(ownerOpenCards(byServer, 'casa')).toBe(1);
  expect(ownerOpenCards(byServer, 'vps')).toBe(0);
  expect(ownerOpenCards(byServer, null)).toBe(0);
});

it('a leitura atrasada não desfaz a pendência gravada depois; a igual mantém o mesmo objeto', () => {
  useAssistantSnapshot.setState({ pendings: {} });
  const base = { id: 'p1', state: 'open', updated_at: '2026-12-16T10:00:00Z' } as AssistantPending;
  const resolved = { ...base, state: 'resolved', updated_at: '2026-12-16T10:05:00Z' } as AssistantPending;
  mergeAssistantPendings('casa', [resolved]);
  mergeAssistantPendings('casa', [base]);
  expect(useAssistantSnapshot.getState().pendings.casa.p1).toBe(resolved);
  mergeAssistantPendings('casa', [{ ...resolved }]);
  expect(useAssistantSnapshot.getState().pendings.casa.p1).toBe(resolved);
  const reopened = { ...resolved, state: 'open', updated_at: '2026-12-16T11:00:00Z' } as AssistantPending;
  mergeAssistantPendings('casa', [reopened]);
  expect(useAssistantSnapshot.getState().pendings.casa.p1).toBe(reopened);
});
