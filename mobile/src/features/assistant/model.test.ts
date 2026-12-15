import { beforeEach, expect, it } from 'vitest';
import { applyAssistantEvent, openCardsTotal, useAssistantLive } from './model';

beforeEach(() => useAssistantLive.setState({ byServer: {} }));

it('evento assistant soma cartões, conta mudanças e ignora frame torto', () => {
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 2 }));
  applyAssistantEvent('casa', '{torto');
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 1 }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1 });
  applyAssistantEvent('trabalho', JSON.stringify({ messages_changed: false, open_cards: 0 }));
  expect(openCardsTotal(useAssistantLive.getState().byServer)).toBe(1);
});
