import { beforeEach, expect, it } from 'vitest';
import { applyAssistantEvent, ownerOpenCards, useAssistantLive } from './model';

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
