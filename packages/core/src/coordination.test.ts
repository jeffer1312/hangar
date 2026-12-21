import { describe, expect, it } from 'vitest';
import {
  buildCoordinationFeed,
  isHiddenCoordinationEvent,
  isInternalCoordReply,
  needsCoordPrefixBuffer,
  parseChildPeerMessage,
  stripInternalCoordPrefix,
} from './coordination';
import type { ChatEvent } from './types';

describe('coordination markers and O(1) filter', () => {
  it('detects and strips [coord-interno] and buffers partial prefixes during streaming', () => {
    expect(isInternalCoordReply('[coord-interno] aguardando irmãs')).toBe(true);
    expect(isInternalCoordReply('  [coord-interno]: conferindo')).toBe(true);
    expect(isInternalCoordReply('Resposta final verificada.')).toBe(false);

    expect(stripInternalCoordPrefix('[coord-interno] aguardando irmãs')).toBe('aguardando irmãs');
    expect(stripInternalCoordPrefix('[coord-interno]: conferindo')).toBe('conferindo');

    expect(needsCoordPrefixBuffer('[')).toBe(true);
    expect(needsCoordPrefixBuffer('[coord-')).toBe(true);
    expect(needsCoordPrefixBuffer('   ')).toBe(true);
    expect(needsCoordPrefixBuffer('[coord-interno]')).toBe(false);
    expect(needsCoordPrefixBuffer('[outro]')).toBe(false);
    expect(needsCoordPrefixBuffer('Olá')).toBe(false);
  });

  it('parses [de: <filha>] [filha] and strips server metadata', () => {
    const raw = '[de: dev-api] [filha] Rota pronta.\n\n[regras de coordenação]\n- Regra\n[coord: nenhuma outra filha ativa aqui]';
    expect(parseChildPeerMessage(raw)).toEqual({
      sender: 'dev-api',
      body: 'Rota pronta.',
    });
    expect(parseChildPeerMessage('[de: par] [contrato] Mensagem horizontal')).toBeNull();
  });

  it('hides only [filha] returns and [coord-interno] replies', () => {
    expect(isHiddenCoordinationEvent({ kind: 'user_msg', text: '[de: dev-api] [filha] ok' })).toBe(true);
    expect(isHiddenCoordinationEvent({ kind: 'assistant_msg', text: '[coord-interno] checando' })).toBe(true);
    expect(isHiddenCoordinationEvent({ kind: 'user_msg', text: '[de: par] [contrato] oi' })).toBe(false);
    expect(isHiddenCoordinationEvent({ kind: 'assistant_msg', text: 'Entrega final' })).toBe(false);
    expect(isHiddenCoordinationEvent({ kind: 'tool_use', text: 'Read' })).toBe(false);
  });

  it('builds bilateral feed from real Hangar MCP payloads and avoids false error alerts', () => {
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
        tool_input: { alvo: 'remota::ui', interaction_id: 'q1', answers: [{ kind: 'choice', labels: ['Omita o campo'] }] },
        ts: 125,
      },
      {
        id: '5',
        kind: 'assistant_msg',
        text: '[coord-interno] aguardando irmã',
        ts: 130,
      },
    ];
    const { items, hiddenCount } = buildCoordinationFeed(events, new Set());
    expect(hiddenCount).toBe(2);
    expect(items.map((i) => [i.kind, i.child, i.text, i.alert])).toEqual([
      ['to_child', 'api', 'Confira a rota', undefined],
      ['from_child', 'api', 'Corrigi o erro em src/routes.rs e nenhum teste falhou.', undefined],
      ['to_child', 'api', 'Adicione teste de borda', undefined],
      ['to_child', 'remota::ui', 'Omita o campo', undefined],
      ['internal', undefined, 'aguardando irmã', undefined],
    ]);
  });
});
