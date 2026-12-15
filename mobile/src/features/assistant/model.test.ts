import { beforeEach, expect, it } from 'vitest';
import { applyAssistantEvent, ownerOpenCards, useAssistantLive } from './model';

beforeEach(() => useAssistantLive.setState({ byServer: {} }));

it('evento assistant guarda cartões, conta mudanças e ignora frame torto', () => {
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 2 }));
  applyAssistantEvent('casa', '{torto');
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 1 }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1, running: false });
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 1, running: true }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1, running: true });
});

it('a contagem do botão é só a da dona, não a soma das máquinas', () => {
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 1 }));
  applyAssistantEvent('trabalho', JSON.stringify({ messages_changed: false, open_cards: 3 }));
  const { byServer } = useAssistantLive.getState();
  expect(ownerOpenCards(byServer, 'casa')).toBe(1);
  expect(ownerOpenCards(byServer, 'vps')).toBe(0);
  expect(ownerOpenCards(byServer, null)).toBe(0);
});
