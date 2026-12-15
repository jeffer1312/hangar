import { beforeEach, expect, it } from 'vitest';
import { applyAssistantEvent, nextRound, openCardsTotal, parseTimes, useAssistantLive } from './model';

beforeEach(() => useAssistantLive.setState({ byServer: {} }));

it('lê horários separados por vírgula e recusa qualquer um inválido', () => {
  expect(parseTimes('14:00, 08:00 14:00')).toEqual(['08:00', '14:00']);
  expect(parseTimes('08:00, 25:00')).toBeNull();
  expect(parseTimes('8:00')).toBeNull();
  expect(parseTimes('  ')).toBeNull();
});

it('próxima rodada respeita os dias marcados e pula para a semana seguinte', () => {
  const settings = { times: ['08:00', '17:00'], weekdays: [1, 2, 3, 4, 5] };
  // Segunda, 15/12/2026, 10:00 → hoje às 17:00.
  expect(nextRound(settings, new Date(2026, 11, 14, 10, 0))).toEqual(new Date(2026, 11, 14, 17, 0));
  // Sexta às 18:00 → segunda às 08:00.
  expect(nextRound(settings, new Date(2026, 11, 18, 18, 0))).toEqual(new Date(2026, 11, 21, 8, 0));
  expect(nextRound({ times: ['08:00'], weekdays: [] }, new Date(2026, 11, 14))).toBeNull();
});

it('evento assistant soma cartões, conta mudanças e ignora frame torto', () => {
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 2 }));
  applyAssistantEvent('casa', '{torto');
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 1 }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1 });
  applyAssistantEvent('trabalho', JSON.stringify({ messages_changed: false, open_cards: 0 }));
  expect(openCardsTotal(useAssistantLive.getState().byServer)).toBe(1);
});
