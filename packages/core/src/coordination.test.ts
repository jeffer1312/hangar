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

function ev(partial: Partial<ChatEvent> & Pick<ChatEvent, 'kind'>): ChatEvent {
  return { id: partial.id ?? 'e1', ...partial };
}

describe('coordination markers and O(1) filter', () => {
  it('identifica e limpa prefixo [coord-interno] sem falsos positivos', () => {
    expect(isInternalCoordReply('[coord-interno] conferindo diff')).toBe(true);
    expect(isInternalCoordReply('  [coord-interno]: aguardando')).toBe(true);
    expect(isInternalCoordReply('Resumo final [coord-interno]')).toBe(false);
    expect(stripInternalCoordPrefix('[coord-interno] — ok')).toBe('ok');
  });

  it('segura prévia ao vivo só enquanto o começo é prefixo parcial de [coord-interno]', () => {
    expect(needsCoordPrefixBuffer('[')).toBe(true);
    expect(needsCoordPrefixBuffer('[coord-')).toBe(true);
    expect(needsCoordPrefixBuffer('[coord-interno]')).toBe(false);
    expect(needsCoordPrefixBuffer('[de: filha]')).toBe(false);
    expect(needsCoordPrefixBuffer('texto normal')).toBe(false);
  });

  it('oculta apenas [de: ...] [filha] e [coord-interno], mantendo ferramentas e pares horizontais', () => {
    expect(parseChildPeerMessage('[de: dev-api] [filha] Pronto em src/a.rs')).toEqual({
      sender: 'dev-api',
      body: 'Pronto em src/a.rs',
    });
    expect(parseChildPeerMessage('[de: par] [contrato] oi')).toBeNull();
    expect(isHiddenCoordinationEvent(ev({ kind: 'user_msg', text: '[de: dev-api] [filha] Pronto' }))).toBe(true);
    expect(isHiddenCoordinationEvent(ev({ kind: 'user_msg', text: '[de: par] [contrato] oi' }))).toBe(false);
    expect(isHiddenCoordinationEvent(ev({ kind: 'assistant_msg', text: '[coord-interno] verificando' }))).toBe(true);
    expect(isHiddenCoordinationEvent(ev({ kind: 'assistant_msg', text: 'Entrega verificada ao dono.' }))).toBe(false);
    expect(isHiddenCoordinationEvent(ev({ kind: 'tool_use', tool_name: 'Read' }))).toBe(false);
  });

  it('monta feed bilateral com retornos, notas internas e envios às filhas', () => {
    const events: ChatEvent[] = [
      ev({ id: '1', kind: 'tool_use', tool_name: 'mcp__hangar__new_session', tool_input: { name: 'dev-api', initial_prompt: 'Faça a rota' } }),
      ev({ id: '2', kind: 'user_msg', text: '[de: dev-api] [filha] pergunta (interaction_id q1): qual porta?' }),
      ev({ id: '3', kind: 'tool_use', tool_name: 'mcp__hangar__child_answer', tool_input: { session: 'dev-api', answer: '8765' } }),
      ev({ id: '4', kind: 'assistant_msg', text: '[coord-interno] respondi a porta para dev-api' }),
      ev({ id: '5', kind: 'assistant_msg', text: 'Tudo pronto e conferido!' }),
    ];
    const { items, hiddenCount } = buildCoordinationFeed(events, new Set(['dev-api']));
    expect(hiddenCount).toBe(2);
    expect(items.map((x) => [x.kind, x.child, x.alert])).toEqual([
      ['to_child', 'dev-api', undefined],
      ['from_child', 'dev-api', 'question'],
      ['to_child', 'dev-api', undefined],
      ['internal', undefined, undefined],
    ]);
  });
});
