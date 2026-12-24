import { describe, expect, it } from 'vitest';
import {
  buildCoordinationFeed,
  collectKnownCoordinationChildren,
  isCoordOnlyReply,
  isHiddenCoordinationEvent,
  isHiddenInternalMessage,
  isInternalCoordReply,
  midTurn,
  isUpdateCoordReply,
  linkedChildrenForParent,
  needsCoordPrefixBuffer,
  parseChildPeerMessage,
  stripCoordReplyPrefix,
  stripInternalCoordPrefix,
  stripUpdateCoordPrefix,
} from './coordination';
import type { ChatEvent } from './types';
import * as m from './paraglide/messages';

describe('coordination markers and O(1) filter', () => {
  it('detects and strips [coord-interno] and [coord-update] and buffers partial prefixes during streaming', () => {
    expect(isInternalCoordReply('[coord-interno] aguardando irmãs')).toBe(true);
    expect(isInternalCoordReply('  [coord-interno]: conferindo')).toBe(true);
    expect(isInternalCoordReply('Resposta final verificada.')).toBe(false);

    expect(isUpdateCoordReply('[coord-update] C5 conferido no código')).toBe(true);
    expect(isUpdateCoordReply('  [coord-update]: resumo')).toBe(true);
    expect(isUpdateCoordReply('[coord-interno] nota')).toBe(false);

    expect(isCoordOnlyReply('[coord-interno] nota')).toBe(true);
    expect(isCoordOnlyReply('[coord-update] boletim')).toBe(true);
    expect(isCoordOnlyReply('Entrega final')).toBe(false);

    expect(stripInternalCoordPrefix('[coord-interno] aguardando irmãs')).toBe('aguardando irmãs');
    expect(stripInternalCoordPrefix('[coord-interno]: conferindo')).toBe('conferindo');
    expect(stripUpdateCoordPrefix('[coord-update] — C5 pronto')).toBe('C5 pronto');
    expect(stripUpdateCoordPrefix('[coord-update]\n- C5 conferido\n- C6 rodando')).toBe('- C5 conferido\n- C6 rodando');
    expect(stripCoordReplyPrefix('[coord-update] C5 pronto')).toBe('C5 pronto');
    expect(stripCoordReplyPrefix('[coord-interno] checando')).toBe('checando');

    expect(needsCoordPrefixBuffer('[')).toBe(true);
    expect(needsCoordPrefixBuffer('[coord-')).toBe(true);
    expect(needsCoordPrefixBuffer('[coord-updat')).toBe(true);
    expect(needsCoordPrefixBuffer('   ')).toBe(true);
    expect(needsCoordPrefixBuffer('[coord-interno]')).toBe(false);
    expect(needsCoordPrefixBuffer('[coord-update]')).toBe(false);
    expect(needsCoordPrefixBuffer('[outro]')).toBe(false);
    expect(needsCoordPrefixBuffer('Olá')).toBe(false);
  });

  it('parses [filha], [filha-recado] and untagged known children while ignoring horizontal peers', () => {
    const raw = '[de: dev-api] [filha] Rota pronta.\n\n[regras de coordenação]\n- Regra\n[coord: nenhuma outra filha ativa aqui]';
    expect(parseChildPeerMessage(raw)).toEqual({
      sender: 'dev-api',
      body: 'Rota pronta.',
      direct: false,
    });
    const direct = '[de: dev-web] [filha-recado] ANDAMENTO W1 pronto\n\n[coord: nenhuma outra filha ativa aqui]';
    expect(parseChildPeerMessage(direct)).toEqual({
      sender: 'dev-web',
      body: 'ANDAMENTO W1 pronto',
      direct: true,
    });
    const untagged = '[de: dev-web] ANDAMENTO W1 sem tag';
    expect(parseChildPeerMessage(untagged)).toBeNull();
    expect(parseChildPeerMessage(untagged, new Set(['dev-web']))).toEqual({
      sender: 'dev-web',
      body: 'ANDAMENTO W1 sem tag',
      direct: true,
    });
    expect(parseChildPeerMessage('[de: par] [contrato] Mensagem horizontal', new Set(['dev-web']))).toBeNull();
    expect(parseChildPeerMessage('[de: par] recado horizontal', new Set(['dev-web']))).toBeNull();
  });

  it('hides child messages, [coord-interno] and [coord-update] without hiding peers or owner replies', () => {
    const known = new Set(['dev-web']);
    expect(isHiddenCoordinationEvent({ kind: 'user_msg', text: '[de: dev-api] [filha] ok' }, known)).toBe(true);
    expect(isHiddenCoordinationEvent({ kind: 'user_msg', text: '[de: dev-web] [filha-recado] ANDAMENTO' }, known)).toBe(true);
    expect(isHiddenCoordinationEvent({ kind: 'user_msg', text: '[de: dev-web] ANDAMENTO sem tag' }, known)).toBe(true);
    expect(isHiddenCoordinationEvent({ kind: 'assistant_msg', text: '[coord-interno] checando' }, known)).toBe(true);
    expect(isHiddenCoordinationEvent({ kind: 'assistant_msg', text: '[coord-update] boletim' }, known)).toBe(true);
    expect(isHiddenCoordinationEvent({ kind: 'user_msg', text: '[de: par] [contrato] oi' }, known)).toBe(false);
    expect(isHiddenCoordinationEvent({ kind: 'user_msg', text: '[de: par] oi' }, known)).toBe(false);
    expect(isHiddenCoordinationEvent({ kind: 'assistant_msg', text: 'Entrega final' }, known)).toBe(false);
    expect(isHiddenCoordinationEvent({ kind: 'tool_use', text: 'Read' }, known)).toBe(false);
  });

  it('takes the text in the middle of an automatic turn out of the conversation', () => {
    const said = (id: string, kind: 'user_msg' | 'assistant_msg', text: string): ChatEvent => ({ id, kind, text });
    const ran = (id: string, tool_name: string): ChatEvent => ({ id, kind: 'tool_use', tool_name, tool_use_id: id });
    const inner = (rest: ChatEvent[], running = false) =>
      [...midTurn([said('u', 'user_msg', 'Começar'), said('a', 'assistant_msg', 'Abri a filha.'), ...rest], new Set(['f']), running).texts].map((ev) => ev.id);
    const notice = said('n', 'user_msg', '[de: f] [filha] pronto');
    const text = said('m', 'assistant_msg', 'Vou conferir.');
    for (const opener of ['[de: f] [filha] pronto', '[painel: espera] Aviso', 'The acme plugin sent a message: build verde']) {
      expect(inner([said('n', 'user_msg', opener), text, ran('b', 'Bash'), said('z', 'assistant_msg', 'Tudo certo.')])).toEqual(['m']);
    }
    expect(inner([notice, text], true)).toEqual(['m']);
    expect(inner([notice, text])).toEqual([]);
    const end = said('z', 'assistant_msg', '[coord-interno] conferido');
    expect(inner([notice, text, ran('b', 'mcp__hangar__close_session')])).toEqual([]);
    expect(inner([notice, text, ran('b', 'Bash'), { ...said('r', 'assistant_msg', 'Nova tentativa'), notice_meta: { kind: 'retry' } }])).toEqual([]);
    for (const call of ['mcp__hangar__notify_owner', 'AskUserQuestion', 'ask', 'question']) {
      expect(inner([notice, text, ran('s', 'ToolSearch'), ran('b', call), end])).toEqual([]);
    }
    expect(inner([notice, text, ran('b', 'Bash'), notice, end])).toEqual([text.id]);
    // O resumo da página antiga vale pelas chamadas que tem dentro; só raciocínio não separa as falas.
    const summary = (ran: number): ChatEvent => ({ id: 'w', kind: 'work', work: {
      to: 'w', thoughts: 1, read: 0, searched: 0, edited: 0, created: 0, ran, other: 0, failures: 0, memories: 0 } });
    expect(inner([notice, text, summary(2), end])).toEqual([text.id]);
    expect(inner([notice, text, summary(0), end])).toEqual([]);
    expect(inner([notice, ran('q', 'AskUserQuestion'), text, ran('b', 'Bash'), end])).toEqual([]);
    expect(inner([notice, said('p', 'user_msg', 'e aí?'), text, ran('b', 'Bash'), end])).toEqual([]);
    expect(inner([said('p', 'user_msg', 'confere'), ran('c', 'Read'), notice, text, ran('b', 'Bash'), end])).toEqual([]);
    expect(inner([notice, said('local-1', 'assistant_msg', 'saída'), ran('b', 'Bash'), end])).toEqual([]);

    const events = [said('a', 'assistant_msg', 'Abri.'), notice, text, ran('b', 'Bash'), end];
    const internal = (running?: boolean) => buildCoordinationFeed(events, new Set(['f']), running).items.filter((i) => i.kind === 'internal').map((i) => i.text);
    expect(internal(false)).toEqual(['Vou conferir.', 'conferido']);
    expect(internal()).toEqual(['conferido']);
  });

  it('hides only [coord-interno] when the new coordination is off', () => {
    expect(isHiddenInternalMessage({ kind: 'assistant_msg', text: '[coord-interno] conferido' })).toBe(true);
    expect(isHiddenInternalMessage({ kind: 'assistant_msg', text: '[coord-update] boletim' })).toBe(false);
    expect(isHiddenInternalMessage({ kind: 'user_msg', text: '[coord-interno] o que é isso?' })).toBe(false);
    const check: ChatEvent = { id: 'check', kind: 'user_msg', text: '[painel: parada] Conferência automática do Hangar' };
    expect(isHiddenInternalMessage(check)).toBe(true);
    expect(isHiddenCoordinationEvent(check)).toBe(true);
    expect(isHiddenInternalMessage({ kind: 'user_msg', text: '[painel: grupo de trabalho] Grupo alterado' })).toBe(false);
  });

  it('builds bilateral feed, separates direct messages and reverses updates newest-first', () => {
    const events: ChatEvent[] = [
      {
        id: '1',
        kind: 'tool_use',
        tool_name: 'mcp__hangar__new_session',
        tool_input: { nome: 'api', initial_prompt: 'Confira a rota' },
        ts: 100,
      },
      {
        id: '2',
        kind: 'user_msg',
        text: '[de: api] [filha] Corrigi o erro em src/routes.rs e nenhum teste falhou.\n\n[coord: nenhuma outra filha ativa aqui]',
        ts: 110,
      },
      {
        id: '2b',
        kind: 'user_msg',
        text: '[de: api] ANDAMENTO C1 entregue',
        ts: 115,
      },
      {
        id: '3',
        kind: 'tool_use',
        tool_name: 'mcp__hangar__send',
        tool_input: { alvo: 'api', texto: 'Adicione teste de borda' },
        ts: 120,
      },
      {
        id: '4',
        kind: 'tool_use',
        tool_name: 'mcp__hangar__child_answer',
        tool_use_id: 'ans-1',
        tool_input: { alvo: 'remota::ui', interaction_id: 'q1', answers: [{ kind: 'choice', labels: ['Omita o campo'] }] },
        ts: 125,
      },
      {
        id: '4r',
        kind: 'tool_result',
        tool_use_id: 'ans-1',
        is_error: false,
        result: 'ok',
        ts: 126,
      },
      {
        id: '5',
        kind: 'assistant_msg',
        text: '[coord-interno] aguardando irmã',
        ts: 130,
      },
      {
        id: '6',
        kind: 'assistant_msg',
        text: '[coord-update] Primeiro boletim',
        ts: 135,
      },
      {
        id: '7',
        kind: 'assistant_msg',
        text: '[coord-update] Segundo boletim',
        ts: 145,
      },
    ];
    expect(collectKnownCoordinationChildren(events, new Set())).toEqual(new Set(['api', 'remota::ui']));

    const { items, updates, hiddenCount, directCount } = buildCoordinationFeed(events, new Set());
    expect(hiddenCount).toBe(5);
    expect(directCount).toBe(1);
    expect(updates.map((u) => [u.id, u.text])).toEqual([
      ['upd-7', 'Segundo boletim'],
      ['upd-6', 'Primeiro boletim'],
    ]);
    expect(items.map((i) => [i.kind, i.child, i.text, i.alert])).toEqual([
      ['to_child', 'api', 'Confira a rota', undefined],
      ['from_child', 'api', 'Corrigi o erro em src/routes.rs e nenhum teste falhou.', undefined],
      ['direct_from_child', 'api', 'ANDAMENTO C1 entregue', undefined],
      ['to_child', 'api', 'Adicione teste de borda', undefined],
      ['to_child', 'remota::ui', 'Omita o campo', undefined],
      ['internal', undefined, 'aguardando irmã', undefined],
    ]);
  });

  it('discovers both local and remote linked children across servers', () => {
    const rows = [
      { name: 'local-api', linked_by: 'pai', serverId: 's1' },
      { name: 'rem-ui', linked_by: 'notebook::pai', serverId: 's2' },
      { name: 'other-child', linked_by: 'outro', serverId: 's2' },
    ];
    const idents = new Map([['s1', 'notebook'], ['s2', 'casa']]);
    const found = linkedChildrenForParent(rows, { serverId: 's1', serverIdent: 'notebook', name: 'pai' }, idents);
    expect(found.map((c) => c.displayName)).toEqual(['casa::rem-ui', 'local-api']);
  });

  it('preserves negative numbers and CLI flags after coord prefixes', () => {
    expect(stripUpdateCoordPrefix('[coord-update] -5% de memória')).toBe('-5% de memória');
    expect(stripUpdateCoordPrefix('[coord-update] --foo bar')).toBe('--foo bar');
    expect(stripUpdateCoordPrefix('[coord-update] - conferindo')).toBe('conferindo');
    expect(stripUpdateCoordPrefix('[coord-update] — conferindo')).toBe('conferindo');
    expect(stripUpdateCoordPrefix('[coord-update]\n- item 1')).toBe('- item 1');
  });

  it('requires a confirmed non-error tool_result before trusting child_answer as link proof', () => {
    const events: ChatEvent[] = [
      {
        id: '1',
        kind: 'tool_use',
        tool_name: 'mcp__hangar__child_answer',
        tool_use_id: 'call-refused',
        tool_input: { alvo: 'par-recusado', answers: ['sim'] },
      },
      {
        id: '2',
        kind: 'tool_result',
        tool_use_id: 'call-refused',
        is_error: true,
        result: 'erro_nao_ligada: par-recusado não é filha ligada',
      },
      {
        id: '3',
        kind: 'tool_use',
        tool_name: 'mcp__hangar__child_answer',
        tool_use_id: 'call-ok',
        tool_input: { alvo: 'filha-ok', answers: ['sim'] },
      },
      {
        id: '4',
        kind: 'tool_result',
        tool_use_id: 'call-ok',
        is_error: false,
        result: 'ok',
      },
    ];
    const known = collectKnownCoordinationChildren(events, new Set());
    expect(known.has('par-recusado')).toBe(false);
    expect(known.has('filha-ok')).toBe(true);
  });

  it('moves automatic notices and known-children group marks out of the conversation', () => {
    const user = (id: string, text: string): ChatEvent => ({ id, kind: 'user_msg', text });
    const known = new Set(['filha-1']);
    const events = [
      user('1', 'The pmedico plugin sent a message: [pmedico] build verde'),
      user('2', '[painel: parada] Conferência'),
      user('3', '[grupo: filha-1] parte 1 pronta'),
      user('4', '[grupo: outra] marco'),
      user('5', '[de fora: ana] oi'),
      user('6', 'texto do dono'),
    ];
    expect(events.map((ev) => isHiddenCoordinationEvent(ev, known))).toEqual([true, true, true, false, false, false]);
    const feed = buildCoordinationFeed(events, known);
    expect(feed.items.map((i) => [i.kind, i.source ?? i.child, i.text])).toEqual([
      ['notice', 'plugin pmedico', 'build verde'],
      ['notice', 'parada', 'Conferência'],
      ['direct_from_child', 'filha-1', 'parte 1 pronta'],
    ]);
    expect([feed.hiddenCount, feed.noticeCount, feed.directCount]).toEqual([3, 2, 1]);
  });

  it('keeps the alert only on the last word exchanged with each child', () => {
    const user = (id: string, text: string): ChatEvent => ({ id, kind: 'user_msg', text });
    const asks = '[filha] pergunta (interaction_id: q1)';
    const answer: ChatEvent = { id: '3', kind: 'tool_use', tool_name: 'mcp__hangar__child_answer', tool_use_id: 'a1', tool_input: { alvo: 'api', answers: ['sim'] } };
    const alerts = (events: ChatEvent[]) => buildCoordinationFeed(events, new Set()).items.map((i) => [i.child, i.alert]);
    const open = [user('1', `[de: api] ${asks}`), user('2', `[de: web] ${asks}`)];
    expect(alerts(open)).toEqual([['api', 'question'], ['web', 'question']]);
    expect(alerts([...open, answer])).toEqual([['api', undefined], ['web', 'question'], ['api', undefined]]);
  });

  it('follows a renamed child: the history of the old name joins the new one', () => {
    const user = (id: string, text: string): ChatEvent => ({ id, kind: 'user_msg', text });
    const rename = (id: string, alvo: string, new_name: string, is_error = false): ChatEvent[] => [
      { id, kind: 'tool_use', tool_name: 'mcp__hangar__session_rename', tool_use_id: id, tool_input: { alvo, new_name } },
      { id: `${id}r`, kind: 'tool_result', tool_use_id: id, is_error, result: '{}' },
    ];
    const names = (events: ChatEvent[], live: string[], seen?: Map<string, string>) =>
      buildCoordinationFeed(events, new Set(live), undefined, seen).items.map((i) => i.child);
    const before = user('1', '[de: a] [filha] pronto');
    const after = user('9', '[de: c] [filha] pronto');
    expect(names([before, ...rename('2', 'casa::a', 'b'), ...rename('3', 'b', 'c'), after], ['c'])).toEqual(['c', 'c']);
    expect(names([before, ...rename('2', 'a', 'b', true)], ['a'])).toEqual(['a']);
    // Troca feita no app: quem a viu foi o cliente. Nome reaproveitado por outra filha viva é dela.
    expect(names([before, after], ['c'], new Map([['a', 'c']]))).toEqual(['c', 'c']);
    expect(names([before, after], ['a', 'c'], new Map([['a', 'c']]))).toEqual(['a', 'c']);
    // O recado sem etiqueta do nome antigo continua fora da conversa.
    const known = collectKnownCoordinationChildren([user('1', '[de: a] oi'), ...rename('2', 'a', 'b')], new Set(['b']));
    expect(isHiddenCoordinationEvent(user('1', '[de: a] oi'), known)).toBe(true);
  });

  it('moves the reports of the agent own subagents to the notices', () => {
    const user = (id: string, text: string): ChatEvent => ({ id, kind: 'user_msg', text });
    const codex = (status: unknown) => `<subagent_notification>${JSON.stringify({ agent_path: '/root/revisor', status })}</subagent_notification>`;
    const events = [
      user('1', '[de: Juiz de Testes] [subagente] Veredito: aprovado'),
      user('2', codex({ completed: 'Sem achados' })),
      user('5', codex({ errored: 'Sem cota' })),
      user('3', '[de: outra] oi'),
      user('4', '<subagent_notification>quebrado</subagent_notification>'),
    ];
    expect(events.map((ev) => isHiddenCoordinationEvent(ev, new Set()))).toEqual([true, true, true, false, false]);
    expect(buildCoordinationFeed(events, new Set()).items.map((i) => [i.kind, i.source, i.text])).toEqual([
      ['notice', 'subagente Juiz de Testes', 'Veredito: aprovado'],
      ['notice', 'subagente revisor', 'Sem achados'],
      ['notice', 'subagente revisor', `${m.subagente_card_falhou()}\n\nSem cota`],
    ]);
  });
});
