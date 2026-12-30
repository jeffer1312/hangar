import { expect, it } from 'vitest';
import type { AssistantCard, AssistantPending, OpenAssistantCard } from './assistant';
import { assistantFilteredText, assistantInbox, assistantInboxErrorText, assistantOwedPeople, assistantOwedWhen, assistantPendingPill, assistantPendingPr, assistantPendingStatus, groupAssistantPendings } from './assistantPending';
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

it('o link vira o PR do GitHub ou o MR do GitLab; o resto não é PR', () => {
  const pr = (link: string | null) => assistantPendingPr({ link });
  expect(pr('https://github.com/dono/repo/pull/1199')).toEqual({ host: 'github.com', repo: 'dono/repo', number: 1199 });
  expect(pr('https://github.com/dono/repo/pull/12/files#diff-1')).toEqual({ host: 'github.com', repo: 'dono/repo', number: 12 });
  expect(pr('https://gitlab.exemplo.dev/time/sub/repo/-/merge_requests/7?tab=notes')).toEqual({ host: 'gitlab.exemplo.dev', repo: 'time/sub/repo', number: 7 });
  for (const link of [null, 'https://github.com/dono/repo/issues/3', 'https://github.com/dono/repo/pull/3x', 'https://exemplo.dev/dono/repo/pull/3']) {
    expect(pr(link)).toBeNull();
  }
});

it('cada pendência cai em um grupo só, e o cartão que nenhuma cita fica solto', () => {
  const open = (card: AssistantCard): OpenAssistantCard => ({ message_id: `m-${card.id}`, at: '2026-12-14T15:00:00Z', card });
  const ask = (...answers: string[]) => ({ session: 'api', question: 'Posso?', answers, reply: 'r1' });
  const pr = 'https://github.com/dono/repo/pull/1';
  const loose = { ...reply, id: 'c9' } as AssistantCard;
  const list = [
    pending({ id: 'velha', stale: 'já mesclado', link: pr, ask: ask('Sim') }),
    pending({ id: 'pr', link: pr, ask: ask('Pode mesclar') }),
    pending({ id: 'sim', ask: ask('Sim'), reply_card: 'c1' }),
    pending({ id: 'resposta', reply_card: 'c1', task_card: 'c2' }),
    pending({ id: 'promessa', kind: 'promised', reply_card: 'c1', task_card: 'c2' }),
    pending({ id: 'promessa-sem-tarefa', kind: 'promised', reply_card: 'c1' }),
    pending({ id: 'escolha', ask: ask('A', 'B'), reply_card: 'c1' }),
    pending({ id: 'aberta', ask: ask(), reply_card: 'c1' }),
    pending({ id: 'cartao-usado', reply_card: 'c7' }),
  ];
  const inbox = assistantInbox(list, [open(reply), open(task), open(loose)]);
  const ids = (group: 'asks' | 'replies' | 'prs' | 'stale' | 'singles') => inbox[group].map((p) => p.id);
  expect(ids('stale')).toEqual(['velha']);
  expect(ids('prs')).toEqual(['pr']);
  expect(ids('asks')).toEqual(['sim']);
  expect(ids('replies')).toEqual(['resposta', 'promessa-sem-tarefa']);
  expect(ids('singles')).toEqual(['promessa', 'escolha', 'aberta', 'cartao-usado']);
  expect(inbox.loose.map((x) => x.card.id)).toEqual(['c9']);
});

it('a entrega que ficaram de fazer tem grupo próprio, e só oferece Cobrar com a mensagem escrita', () => {
  const owed = pending({ id: 'entrega', owed: { due: '2026-12-15' }, reply_card: 'c1', task_card: 'c2' });
  expect(assistantInbox([owed, pending({ id: 'velha', owed: {}, stale: 'já veio' })], []).owed.map((p) => p.id)).toEqual(['entrega']);
  expect(groupAssistantPendings([owed, pending({ id: 'outra' })]).map((g) => g.kind)).toEqual(['waiting', 'owed']);
  expect(assistantPendingPill(owed, reply, task)).toEqual({ kind: 'charge' });
  expect(assistantPendingPill(owed, { ...reply, state: 'sent' } as AssistantCard, task)).toBeNull();
  expect(assistantOwedPeople([owed, { ...owed, id: 'mais-uma', who: 'ana ' }, { ...owed, id: 'outra', who: 'Rafael' }])).toBe(2);
});

it('o atraso conta dias do calendário, com ou sem dia combinado', () => {
  const at = new Date(2026, 11, 14, 23, 0).toISOString();
  const now = new Date(2026, 11, 17, 0, 30);
  const when = (due?: string) => assistantOwedWhen({ at, owed: { due } }, now);
  expect(when('2026-12-16')).toBe(m.assistant_owed_due_yesterday());
  expect(when('2026-12-10')).toContain('10');
  expect(when()).toBe(m.assistant_owed_days_many({ count: 3 }));
  expect(assistantOwedWhen({ at: 'ontem', owed: {} }, now)).toBeNull();
});

it('o cartão citado por pendência que não está mais aberta não fica solto', () => {
  const cards = ['c1', 'c9'].map((id): OpenAssistantCard => ({ message_id: `m-${id}`, at: '2026-12-14T15:00:00Z', card: { ...reply, id } as AssistantCard }));
  expect(assistantInbox([], cards, ['c1']).loose.map((x) => x.card.id)).toEqual(['c9']);
  // Servidor sem o campo: os dois ficam.
  expect(assistantInbox([], cards).loose).toHaveLength(2);
});

it('o erro da lista vem do código; sem resposta, a frase de incerto', () => {
  expect(assistantInboxErrorText({ status: 409, code: 'assistant_ask_gone' }, 'incerto')).toBe(m.assistant_inbox_err_gone());
  expect(assistantInboxErrorText({ status: 500, code: 'assistant_ask_unsaved' }, 'incerto')).toBe(m.assistant_inbox_err_unsaved());
  expect(assistantInboxErrorText({ status: 409, code: 'assistant_pending_closed' })).toBe(m.assistant_inbox_err_closed());
  expect(assistantInboxErrorText(new TypeError('Network request failed'), 'incerto')).toBe('incerto');
  expect(assistantInboxErrorText(new Error('caiu'))).toBe('caiu');
});
