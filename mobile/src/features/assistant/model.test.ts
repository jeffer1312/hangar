import { beforeEach, expect, it } from 'vitest';
import { applyAssistantEvent, cardLinkIds, openCardsTotal, parseTimes, splitCardLinks, useAssistantLive } from './model';

beforeEach(() => useAssistantLive.setState({ byServer: {} }));

it('lê horários separados por vírgula e recusa qualquer um inválido', () => {
  expect(parseTimes('14:00, 08:00 14:00')).toEqual(['08:00', '14:00']);
  expect(parseTimes('08:00, 25:00')).toBeNull();
  expect(parseTimes('8:00')).toBeNull();
  expect(parseTimes('  ')).toBeNull();
});

it('evento assistant soma cartões, conta mudanças e ignora frame torto', () => {
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 2 }));
  applyAssistantEvent('casa', '{torto');
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 1 }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1 });
  applyAssistantEvent('trabalho', JSON.stringify({ messages_changed: false, open_cards: 0 }));
  expect(openCardsTotal(useAssistantLive.getState().byServer)).toBe(1);
});

it('resumo: cada link de cartão vira item, e a linha de baixo é o motivo dele', () => {
  const text = '**Bom dia, Ana!**\nDuas coisas hoje.\n- [Revisar o PR](assistant-card:k1)\n  O Ciclano pediu.\n- [Responder](assistant-card:k2)\nEle te marcou.\n\nFim.';
  expect(splitCardLinks(text)).toEqual([
    { kind: 'markdown', text: '**Bom dia, Ana!**\nDuas coisas hoje.' },
    { kind: 'card', id: 'k1', title: 'Revisar o PR', bullet: true },
    { kind: 'why', text: 'O Ciclano pediu.' },
    { kind: 'card', id: 'k2', title: 'Responder', bullet: true },
    { kind: 'why', text: 'Ele te marcou.' },
    { kind: 'markdown', text: 'Fim.' },
  ]);
  expect(cardLinkIds(text)).toEqual(['k1', 'k2']);
});

it('link no meio da frase mantém o texto antes dele', () => {
  expect(splitCardLinks('Ela confirmou a demo. [Mandar o link](assistant-card:k3)')).toEqual([
    { kind: 'markdown', text: 'Ela confirmou a demo.' },
    { kind: 'card', id: 'k3', title: 'Mandar o link', bullet: false },
  ]);
});
