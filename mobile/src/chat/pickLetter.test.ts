import { beforeEach, expect, it, vi } from 'vitest';
import type { ConversationDraft } from '../stores/drafts';

const store = vi.hoisted(() => ({ draft: null as ConversationDraft | null, updates: 0, queueEdit: null as object | null }));
vi.mock('../stores/drafts', async (original) => ({
  ...await original<typeof import('../stores/drafts')>(),
  readDraft: () => store.draft,
  writeDraft: (_s: string, _n: string, value: ConversationDraft) => { store.draft = value; },
}));
vi.mock('../stores/chat', () => ({
  chatStore: () => ({ use: { setState: () => { store.updates++; }, getState: () => ({ queueEdit: store.queueEdit }) } }),
}));

const { pickLetter } = await import('./pickLetter');
const { forgetLetteredPicks, parkLetteredPicks, recoverLetteredPicks, restoreLetteredPicks, useLetteredPicks } = await import('../stores/letteredPicks');

const text = () => store.draft?.text;
const typed = (value: string) => {
  store.draft = { version: 1, text: value, revision: 1, transcript: null, attachments: [], submission: null };
};

beforeEach(() => {
  store.draft = null;
  store.updates = 0;
  store.queueEdit = null;
  useLetteredPicks.setState({}, true);
});

it('cada toque marca ou desmarca a letra e o campo acompanha, sem perder o que foi digitado', () => {
  typed('obs');
  pickLetter('s', 'n', 'm1', 1, 'A');
  expect(text()).toBe('obs 1A');
  typed('obs 1A quero o azul');
  pickLetter('s', 'n', 'm1', 2, 'B');
  expect(text()).toBe('obs 1A quero o azul 2B');
  pickLetter('s', 'n', 'm1', 1, 'C');
  expect(text()).toBe('obs 1AC quero o azul 2B');
  pickLetter('s', 'n', 'm1', 1, 'A');
  pickLetter('s', 'n', 'm1', 1, 'C');
  expect(text()).toBe('obs quero o azul 2B');
  expect(store.updates).toBe(5);
  expect(useLetteredPicks.getState()['s::n']!.picks.get(2)).toBe('B');
});

it('resposta nova recomeça a escolha e troca o texto que a anterior pôs no campo', () => {
  pickLetter('s', 'n', 'm1', null, 'A');
  expect(text()).toBe('A');
  pickLetter('s', 'n', 'm2', null, 'B');
  expect(text()).toBe('B');
  expect([...useLetteredPicks.getState()['s::n']!.picks]).toEqual([[null, 'B']]);
});

it('depois do envio, o que a pessoa digitar igual à resposta não é trocado', () => {
  pickLetter('s', 'n', 'm1', null, 'A');
  forgetLetteredPicks('s', 'n');
  typed('A sim');
  pickLetter('s', 'n', 'm1', null, 'B');
  expect(text()).toBe('A sim B');
});

it('envio que falhou devolve as letras com o texto: o próximo toque troca a resposta, sem duplicar', () => {
  pickLetter('s', 'n', 'm1', 1, 'A');
  pickLetter('s', 'n', 'm1', 2, 'B');
  const sent = forgetLetteredPicks('s', 'n');
  expect(useLetteredPicks.getState()['s::n']).toBeUndefined();
  typed('1A 2B');
  restoreLetteredPicks('s', 'n', sent!);
  pickLetter('s', 'n', 'm1', 1, 'C');
  expect(text()).toBe('1AC 2B');
});

it('editando uma mensagem da fila, o toque não marca a letra nem mexe no rascunho guardado', () => {
  typed('rascunho');
  store.queueEdit = { entryId: 'q1' };
  expect(pickLetter('s', 'n', 'm1', 1, 'A')).toBe(false);
  expect(text()).toBe('rascunho');
  expect(useLetteredPicks.getState()['s::n']).toBeUndefined();
  expect(store.updates).toBe(0);
});

it('o Recuperar traz as letras do envio que falhou, mas não por cima de letras marcadas depois', () => {
  pickLetter('s', 'n', 'm1', 1, 'A');
  const sent = forgetLetteredPicks('s', 'n')!;
  parkLetteredPicks('s', 'n', '1A', sent);
  recoverLetteredPicks('s', 'n', '1A');
  expect(useLetteredPicks.getState()['s::n']).toBe(sent);

  forgetLetteredPicks('s', 'n');
  parkLetteredPicks('s', 'n', '1A', sent);
  pickLetter('s', 'n', 'm2', null, 'B');
  const fresh = useLetteredPicks.getState()['s::n'];
  recoverLetteredPicks('s', 'n', '1A');
  expect(useLetteredPicks.getState()['s::n']).toBe(fresh);
});

it('o ditado entre duas respostas segue acompanhado quando um toque mexe nas duas', () => {
  pickLetter('s', 'n', 'm1', 1, 'A');
  pickLetter('s', 'n', 'm1', 2, 'B');
  typed('1A quero o azul');
  store.draft = { ...store.draft!, spans: { text: '1A quero o azul', list: [{ id: 'd1', start: 3, end: 15, typed: [], joined: false }] } };
  pickLetter('s', 'n', 'm1', 1, 'C');
  expect(text()).toBe('1AC quero o azul 2B');
  expect(store.draft?.spans?.list).toMatchObject([{ id: 'd1', start: 4, end: 16, typed: [] }]);
});
