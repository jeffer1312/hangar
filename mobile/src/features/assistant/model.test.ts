import { beforeEach, expect, it, vi } from 'vitest';
import type { AssistantPending } from '@hangar/core';
import { prefs } from '../../stores/prefs';
import { applyAssistantEvent, mergeAssistantPendings, ownerUnseenCards, patchAssistantDraft, setAssistantCounts, useAssistantLive, useAssistantSnapshot } from './model';

const phone = vi.hoisted(() => new Map<string, string>());
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({
  getString: (key: string) => phone.get(key), set: (key: string, value: string) => { phone.set(key, value); },
}) }));

beforeEach(() => useAssistantLive.setState({ byServer: {} }));

it('evento assistant guarda cartões, conta mudanças e ignora frame torto', () => {
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 2 }));
  applyAssistantEvent('casa', '{torto');
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 1 }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1, running: false, pendingsRev: 0, reading: null });
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 1, running: true }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1, running: true, pendingsRev: 0, reading: null });
  // Só as pendências mudaram: o evento conta, para a conversa reler as pendências.
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 1, running: true, open_pendings: 3, pendings_rev: 7 }));
  expect(useAssistantLive.getState().byServer.casa).toEqual({ openCards: 1, changes: 1, running: true, pendingsRev: 7, reading: null });
  // O que a rodada lê agora chega sozinho no evento; valor que não é texto conta como nada.
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 1, running: true, pendings_rev: 7, reading: 'Slack' }));
  expect(useAssistantLive.getState().byServer.casa?.reading).toBe('Slack');
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 1, running: true, pendings_rev: 7, reading: 3 }));
  expect(useAssistantLive.getState().byServer.casa?.reading).toBeNull();
});

it('o texto do campo volta com o app reaberto; sem ir ao disco, quem o escreveu fica sabendo', async () => {
  const mentions = [{ token: '@site', target: 'maquina::site', name: 'site' }];
  expect(patchAssistantDraft('casa', { text: 'fala ditada', mentions, sending: true })).toBe(true);
  const write = vi.spyOn(prefs, 'set').mockImplementationOnce(() => { throw new Error('disco cheio'); });
  expect(patchAssistantDraft('casa', { text: 'fala ditada e outra' })).toBe(false);
  write.mockRestore();
  vi.resetModules();
  const reopened = await import('./model');
  expect(reopened.assistantDraft('casa')).toEqual({ text: 'fala ditada', mentions, sending: false });
});

it('a contagem do botão é só a da dona, não a soma das máquinas', () => {
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 1 }));
  applyAssistantEvent('trabalho', JSON.stringify({ messages_changed: false, open_cards: 3 }));
  const { byServer } = useAssistantLive.getState();
  expect(ownerUnseenCards(byServer, 'casa')).toBe(1);
  expect(ownerUnseenCards(byServer, 'vps')).toBe(0);
  expect(ownerUnseenCards(byServer, null)).toBe(0);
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

it('o que espera o dono vem do evento e sobrevive à contagem de cartões; servidor antigo fica sem', () => {
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 2 }));
  expect(useAssistantLive.getState().byServer.casa?.inbox).toBeUndefined();
  applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 2, inbox: 7 }));
  setAssistantCounts('casa', 1, 0);
  expect(useAssistantLive.getState().byServer.casa).toMatchObject({ openCards: 1, inbox: 7 });
});

it('a marca da aparência vem do evento, avisa quando muda e sobrevive à contagem de cartões', () => {
  const event = (rev: string) => applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 2, look_rev: rev }));
  event('a');
  const first = useAssistantLive.getState().byServer.casa;
  event('a');
  expect(useAssistantLive.getState().byServer.casa).toBe(first);
  event('b');
  setAssistantCounts('casa', 1, 0);
  expect(useAssistantLive.getState().byServer.casa?.lookRev).toBe('b');
});
