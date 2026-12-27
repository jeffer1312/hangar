import { beforeEach, describe, expect, it } from 'vitest';
import type { ContextRef, ModelRef, QuoteRef } from '@hangar/core';
import {
  addContextRef, addModelContextRef, addSessionContextRef, contextRefsKey, contextRefsSnapshot, moveMentionRefs, reconcileSessionContextRefs, removeContextRef, removeSentContextRefs, setContextRefComment,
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
    removeContextRef(key, 0);
    expect(refs().map(textOf)).toEqual(['b']);
    removeContextRef(key, 0);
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
    removeContextRef(key, 0);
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
    moveMentionRefs(key, 'a', false);
    expect(refs()[0]).toMatchObject({ account: '/casa' });
    moveMentionRefs(key, 'b', false);
    expect(refs()).toMatchObject([{ account: '', accountLabel: '' }, { target: 'pc-a::api' }]);
    moveMentionRefs(key, 'convite', true);
    expect(refs()).toEqual([]);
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
