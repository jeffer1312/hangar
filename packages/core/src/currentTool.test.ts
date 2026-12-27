import { describe, expect, it } from 'vitest';
import { currentTool, pendingTool } from './currentTool';
import fixtures from './currentTool.fixtures.json';
import type { ChatEvent } from './types';

describe('a ferramenta em uso', () => {
  it.each(fixtures.cases)('$name $input', ({ name, input, expected }) => {
    expect(currentTool(name, input as Record<string, unknown>)).toEqual(expected);
  });

  const use = (id: string, tool_name: string, tool_input = {}): ChatEvent => ({ id, kind: 'tool_use', tool_use_id: id, tool_name, tool_input });
  const result = (id: string): ChatEvent => ({ id: `res:${id}`, kind: 'tool_result', tool_use_id: id });
  const user = (id: string): ChatEvent => ({ id, kind: 'user_msg', text: 'vai' });

  it('é a última chamada sem resultado do turno atual', () => {
    const events = [user('u'), use('a', 'Read', { file_path: '/a.rs' }), result('a'), use('b', 'Bash', { command: 'cargo build' }), use('c', 'Grep'), result('c')];
    expect(pendingTool(events)?.target).toBe('cargo build');
    expect(pendingTool(events.slice(0, 3))).toBeNull();
  });

  it('ignora a chamada órfã de antes da última mensagem, e a mensagem na fila ou barrada não abre turno', () => {
    const orphan = [use('a', 'Bash', { command: 'cargo build' }), user('u')];
    expect(pendingTool(orphan)).toBeNull();
    for (const id of ['queued-1', 'held:abc', 'local-notice-1']) expect(pendingTool([...orphan, use('b', 'Read', { file_path: '/x/app.rs' }), user(id)])?.target, id).toBe('app.rs');
  });
});
