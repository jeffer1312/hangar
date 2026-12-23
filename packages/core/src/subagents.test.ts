import { describe, expect, it } from 'vitest';
import { childRequest, isSubagent, subagentCalls, subagentTitle } from './subagents';
import type { ChatEvent } from './types';

const call = (id: string, input: Record<string, unknown>): ChatEvent =>
  ({ id, kind: 'tool_use', tool_name: 'mcp__hangar__new_session', tool_use_id: id, tool_input: input, ts: 10 }) as unknown as ChatEvent;
const result = (id: string, text: string, is_error = false): ChatEvent =>
  ({ id: `r-${id}`, kind: 'tool_result', tool_use_id: id, result: text, is_error }) as unknown as ChatEvent;

describe('subagentCalls', () => {
  it('só as chamadas de subagente que abriram, com o nome da resposta', () => {
    const events = [
      call('a', { nome: 'revisar-plano', subagent: true, provider: 'claude', model: 'opus', conta: 'casa' }), result('a', '{"name": "revisar-plano-2"}'),
      call('b', { nome: 'filha-comum' }), result('b', '{"name": "filha-comum"}'),
      call('c', { nome: 'recusada', subagent: true }), result('c', 'erro', true),
      call('d', { nome: 'abrindo', subagent: true }),
    ];
    expect(subagentCalls(events).map((c) => [c.name, c.opened])).toEqual([['revisar-plano-2', true], ['abrindo', false]]);
    expect(subagentCalls(events)[0]).toMatchObject({ eventId: 'a', provider: 'claude', model: 'opus', account: 'casa', ts: 10 });
  });
});

describe('childRequest', () => {
  const line = "Você é filha ligada de 'pai': sua resposta final volta sozinha ao pai; não a mande por `send`. Dúvida que trava vira pergunta (AskUserQuestion), que chega ao pai.";
  it('tira só a linha da filha, nas duas variantes', () => {
    expect(childRequest(`${line} Procure furos.\nQue chega ao pai.`)).toBe('Procure furos.\nQue chega ao pai.');
    expect(childRequest(`${line} Turno que só registra espera (build) começa com \`[coord-interno]\` e não volta ao pai; a entrega vai sem o marcador. Procure furos.`)).toBe('Procure furos.');
    expect(childRequest('Procure furos.')).toBeNull();
  });
});

describe('subagente na lista', () => {
  it('só enquanto tem pai', () => {
    expect(isSubagent({ subagent: true, linked_by: 'pai' })).toBe(true);
    expect(isSubagent({ subagent: true, linked_by: null })).toBe(false);
    expect(isSubagent({ linked_by: 'pai' })).toBe(false);
  });

  it('o título é a descrição, senão o nome sem hífens', () => {
    expect(subagentTitle('revisar-plano')).toBe('Revisar plano');
    expect(subagentTitle('x', { description: ' Procurar furos ' })).toBe('Procurar furos');
  });
});
