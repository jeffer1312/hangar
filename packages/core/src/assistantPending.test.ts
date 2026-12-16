import { expect, it } from 'vitest';
import type { AssistantCard, AssistantPending } from './assistant';
import { assistantFilteredText, assistantPendingPill, assistantPendingStatus, groupAssistantPendings } from './assistantPending';
import * as m from './paraglide/messages';

const pending = (over: Partial<AssistantPending> = {}): AssistantPending => ({
  id: 'p1', key: 'slack:dm:1', kind: 'waiting', source: 'slack', who: 'Ana', title: 'Vídeo', why: 'há 2 dias', quote: null, link: null,
  at: '2026-12-14T14:12:00Z', state: 'open', session: null, reply_card: null, task_card: null, snooze_until: null, resolved_reason: null,
  created_at: '2026-12-14T15:00:00Z', updated_at: '2026-12-14T15:00:00Z', ...over,
});
const reply = { id: 'c1', type: 'action', state: 'open', error: null, integration: 'Slack', tool: 'send_message', arguments: { text: 'Opa' },
  preview: 'para D1: Opa', config_fingerprint: 'f' } as AssistantCard;
const task = { id: 'c2', type: 'task', state: 'open', error: null, title: 'Vídeo', context: 'x', cwd: null, provider: null, links: [] } as AssistantCard;

it('a pílula segue os cartões abertos; cartão já usado ou pendência fora de aberta não oferecem nada', () => {
  expect(assistantPendingPill(pending({ reply_card: 'c1', task_card: 'c2' }), reply, task)).toEqual({ kind: 'view' });
  expect(assistantPendingPill(pending({ reply_card: 'c1' }), reply, undefined)).toEqual({ kind: 'reply' });
  expect(assistantPendingPill(pending({ task_card: 'c2' }), undefined, task)).toEqual({ kind: 'start', card: task });
  expect(assistantPendingPill(pending({ kind: 'hangar', session: 'PM-1' }), undefined, undefined)).toEqual({ kind: 'session', session: 'PM-1' });
  expect(assistantPendingPill(pending({ reply_card: 'c1' }), { ...reply, state: 'sent' } as AssistantCard, undefined)).toBeNull();
  expect(assistantPendingPill(pending({ reply_card: 'c1', state: 'working' }), reply, undefined)).toBeNull();
  // A tarefa iniciada some da conversa: a linha em andamento leva à sessão dela.
  const started = { ...task, state: 'started', session: 'PM-9' } as AssistantCard;
  expect(assistantPendingPill(pending({ task_card: 'c2', state: 'working', session: 'PM-9' }), undefined, started)).toEqual({ kind: 'session', session: 'PM-9' });
  expect(assistantPendingPill(pending({ task_card: 'c2', state: 'working' }), undefined, { ...task, state: 'started' } as AssistantCard)).toBeNull();
  // A pendência reaberta vem sem os cartões: no Hangar com sessão, Abrir sessão.
  expect(assistantPendingPill(pending({ kind: 'hangar', session: 'PM-3' }), undefined, undefined)).toEqual({ kind: 'session', session: 'PM-3' });
});

it('o estado sem pílula: verde em andamento e resolvida, apagado no adiamento com a volta formatada', () => {
  const when = (at: string) => `<${at}>`;
  expect(assistantPendingStatus(pending({ state: 'working' }), when)).toEqual({ text: m.assistant_pending_working(), ok: true });
  expect(assistantPendingStatus(pending({ state: 'snoozed', snooze_until: 'amanha' }), when))
    .toEqual({ text: m.assistant_pending_snoozed({ when: '<amanha>' }), ok: false });
  expect(assistantPendingStatus(pending(), when)).toBeNull();
});

it('agrupa na ordem esperando, prometeu, Hangar, sem grupo vazio', () => {
  const list = [pending({ id: 'a', kind: 'hangar' }), pending({ id: 'b' }), pending({ id: 'c', kind: 'hangar' })];
  expect(groupAssistantPendings(list).map((g) => [g.kind, g.items.map((p) => p.id)])).toEqual([['waiting', ['b']], ['hangar', ['a', 'c']]]);
});

it('o "deixei de fora" conta por motivo, no singular com uma só', () => {
  const bots = Array.from({ length: 6 }, (_, i) => ({ title: `bot ${i}`, reason: 'bot' as const }));
  expect(assistantFilteredText([...bots, { title: 'fyi', reason: 'fyi' }])).toBe(m.assistant_pending_filtered({ n: 7,
    reasons: [m.assistant_pending_filtered_bot({ n: 6 }), m.assistant_pending_filtered_fyi({ n: 1 })].join(', ') }));
  expect(assistantFilteredText([{ title: 'x', reason: 'other' }]))
    .toBe(m.assistant_pending_filtered_one({ reasons: m.assistant_pending_filtered_other({ n: 1 }) }));
});
