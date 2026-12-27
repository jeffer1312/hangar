import { beforeEach, describe, expect, it } from 'vitest';
import type { ContextRef, ModelRef, QuoteRef } from '@hangar/core';
import {
  addContextRef, addModelContextRef, addSessionContextRef, contextRefsKey, contextRefsSnapshot, _forgetCarriedMentionsForTests, openNewChatTray, refsSeenFrom, reconcileSessionContextRefs, removeContextRef, removeSentContextRefs, saveNewChatTray, setContextRefComment,
  useContextRefs,
} from './contextRefs';

const q = (text: string): QuoteRef => ({ kind: 'quote', source: 'ev', before: '', after: '', text, comment: '' });
const key = contextRefsKey('srv', 'sess');
const refs = () => useContextRefs.getState().drafts[key] ?? [];
const textOf = (r: ContextRef) => (r.kind === 'quote' ? r.text : '');

beforeEach(() => useContextRefs.setState({ drafts: {} }));

describe('contextRefs (app)', () => {
  it('acrescenta, comenta e remove por conversa', () => {
    addContextRef(key, q('a'));
    addContextRef(key, q('b'));
    addContextRef(contextRefsKey('srv', 'outra'), q('c'));
    setContextRefComment(key, refs()[1].draftId, 'muda isto');
    expect(refs().map((r) => [textOf(r), r.comment])).toEqual([['a', ''], ['b', 'muda isto']]);
    removeContextRef(key, refs()[0].draftId);
    expect(refs().map(textOf)).toEqual(['b']);
    removeContextRef(key, refs()[0].draftId);
    expect(key in useContextRefs.getState().drafts).toBe(false);
    expect(useContextRefs.getState().drafts[contextRefsKey('srv', 'outra')]).toHaveLength(1);
  });

  it('o envio tira só as citações enviadas', () => {
    addContextRef(key, q('a'));
    const sent = [...refs()];
    addContextRef(key, q('nova durante o envio'));
    removeSentContextRefs(key, sent);
    expect(refs().map(textOf)).toEqual(['nova durante o envio']);
  });

  it('comentário editado durante o envio não deixa a citação enviada na bandeja', () => {
    addContextRef(key, q('a'));
    const sent = [...contextRefsSnapshot(key)];
    setContextRefComment(key, refs()[0].draftId, 'editado no meio do envio');
    removeSentContextRefs(key, sent);
    expect(contextRefsSnapshot(key)).toEqual([]);
  });

  it('comentário segue a citação mesmo quando outra de antes sai da bandeja', () => {
    addContextRef(key, q('a'));
    addContextRef(key, q('b'));
    const b = refs()[1].draftId;
    removeContextRef(key, refs()[0].draftId);
    setContextRefComment(key, b, 'na b');
    expect(refs().map((r) => [textOf(r), r.comment])).toEqual([['b', 'na b']]);
  });

  it('itens iguais têm identidades diferentes; o comentário guarda o espaço do fim', () => {
    addContextRef(key, q('a'));
    addContextRef(key, q('a'));
    const [first, second] = refs();
    expect(first.draftId).not.toBe(second.draftId);
    setContextRefComment(key, second.draftId, 'deixe ');
    removeSentContextRefs(key, [first]);
    expect(refs()).toEqual([{ ...q('a'), comment: 'deixe ', draftId: second.draftId }]);
  });

  it('trocar a máquina da conversa nova tira a conta do modelo; na máquina de outra pessoa saem as menções às próprias', () => {
    const model: ModelRef = { kind: 'model', provider: 'claude', model: 'opus', label: 'Opus', account: '/casa', accountLabel: 'Casa', token: 'Opus', comment: '' };
    addModelContextRef(key, { ...model, serverId: 'a' });
    addSessionContextRef(key, { kind: 'session', target: 'pc-a::api', name: 'api', machine: 'pc-a', machineLabel: 'PC A', token: '@api', comment: '', serverId: 'a' });
    expect(refsSeenFrom(refs(), 'b', false)).toMatchObject([{ account: '', accountLabel: '' }, { target: 'pc-a::api' }]);
    expect(refsSeenFrom(refs(), 'convite', true)).toEqual([]);
    // De volta à máquina da escolha, nada se perdeu.
    expect(refsSeenFrom(refs(), 'a', false)).toMatchObject([{ account: '/casa' }, { target: 'api' }]);
  });

  it('sessão escolhida sem o identificador da máquina só vale na máquina dela', () => {
    addSessionContextRef(key, { kind: 'session', target: 'api', name: 'api', machine: '', machineLabel: 'PC A', token: '@api', comment: '', serverId: 'a' });
    expect(refsSeenFrom(refs(), 'a', false)).toMatchObject([{ target: 'api' }]);
    expect(refsSeenFrom(refs(), 'b', false)).toEqual([]);
  });

  it('a bandeja da conversa nova volta com o app reaberto, e cada tela aberta tem a sua', () => {
    const [home, create] = ['home', 'create'];
    const tokens = (tray: string) => contextRefsSnapshot(tray).map((r) => ('token' in r ? r.token : r.kind));
    const closeHome = openNewChatTray(home);
    addSessionContextRef(home, { kind: 'session', target: 'pc-a::api', name: 'api', machine: 'pc-a', machineLabel: 'PC A', token: '@api', comment: '', serverId: 'a' });
    saveNewChatTray(home);
    closeHome();
    _forgetCarriedMentionsForTests();
    openNewChatTray(home);
    expect(tokens(home)).toEqual(['@api']);
    const closeCreate = openNewChatTray(create);
    reconcileSessionContextRefs(create, '');
    saveNewChatTray(create);
    closeCreate();
    expect(tokens(home)).toEqual(['@api']);
    openNewChatTray(create)();
    expect(tokens(create)).toEqual([]);
    // Quem voltou à inicial e continuou escrevendo grava a dela de novo.
    saveNewChatTray(home);
    _forgetCarriedMentionsForTests();
    openNewChatTray(create);
    expect(tokens(create)).toEqual(['@api']);
  });

  it('modelo com o mesmo nome no texto é um só, e sai quando o nome sai', () => {
    const model = (account: string): ModelRef => ({ kind: 'model', provider: 'claude', model: 'opus', label: 'Opus', account, accountLabel: account, token: 'Opus', comment: '' });
    addContextRef(key, q('a'));
    addModelContextRef(key, model('casa'));
    addModelContextRef(key, model('trabalho'));
    expect(refs().map((r) => (r.kind === 'model' ? r.account : r.kind))).toEqual(['quote', 'trabalho']);
    reconcileSessionContextRefs(key, 'pede pro Opus revisar');
    expect(refs()).toHaveLength(2);
    reconcileSessionContextRefs(key, 'pede pro Opu revisar');
    expect(refs().map((r) => r.kind)).toEqual(['quote']);
  });
});
