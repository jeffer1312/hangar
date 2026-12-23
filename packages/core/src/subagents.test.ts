import { describe, expect, it } from 'vitest';
import requests from './childRequest.fixtures.json';
import { childRequest, isSubagent, isSubagentAsk, subagentCalls, subagentPhase, subagentRowOf, subagentTitle } from './subagents';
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

  it('sem a ferramenta, o comando do hangar-send vale igual', () => {
    const shell = (id: string, command: string, key = 'command'): ChatEvent =>
      ({ id, kind: 'tool_use', tool_name: 'Bash', tool_use_id: id, tool_input: { [key]: command }, ts: 10 }) as unknown as ChatEvent;
    const asked = shell('a', "~/.local/bin/hangar-send --new procurar-furos /tmp --provider codex --model gpt-6 --conta 'casa' --como-subagente --prompt 'x'");
    expect(subagentCalls([asked])).toEqual([
      { eventId: 'a', name: 'procurar-furos', provider: 'codex', model: 'gpt-6', account: 'casa', ts: 10, opened: false },
    ]);
    expect(subagentCalls([asked, result('a', 'sessão criada: procurar-furos-2 (/tmp) [codex]')])[0]).toMatchObject({ name: 'procurar-furos-2', opened: true });
    expect(subagentCalls([asked, result('a', 'erro', true)])).toEqual([]);
    expect(isSubagentAsk(shell('b', 'hangar-send --new "furos" --como-subagente', 'cmd'))).toBe(true);
    for (const other of ['hangar-send --new filha /tmp', 'hangar-send --help | grep -- --como-subagente', 'ls']) expect(isSubagentAsk(shell('c', other)), other).toBe(false);
  });
});

describe('subagentRowOf', () => {
  const rows = [{ name: 'conferir', opened_as: 'rever' }, { name: 'buscar' }];
  it('acha pelo nome atual e, no que mudou de nome, pelo nome com que abriu', () => {
    expect(['rever', 'buscar', 'outro'].map((name) => subagentRowOf(rows, name)?.name)).toEqual(['conferir', 'buscar', undefined]);
    // O nome atual de quem mudou não é o da chamada, e o nome que ficou livre é de quem o usa agora.
    expect(subagentRowOf(rows, 'conferir')).toBeUndefined();
    expect(subagentRowOf([...rows, { name: 'rever' }], 'rever')?.name).toBe('rever');
  });
});

describe('subagentPhase', () => {
  const NOW = 1_000;
  type Row = NonNullable<Parameters<typeof subagentPhase>[1]>;
  const absent = (opened: boolean, age: number | null, listed = true) => subagentPhase({ opened, ts: age === null ? null : NOW - age }, undefined, listed, NOW);
  const seen = (row: Partial<Row>, age: number | null = 3) => subagentPhase({ opened: true, ts: age === null ? null : NOW - age }, { state: 'idle', ...row }, true, NOW);

  it('fora da lista: a chamada sem volta abre por três minutos, a que voltou espera a lista e depois fechou', () => {
    expect([absent(false, null), absent(false, 179), absent(false, 180)]).toEqual(['opening', 'opening', 'unknown']);
    expect([absent(true, 19), absent(true, 20), absent(true, null)]).toEqual(['opening', 'closed', 'closed']);
    expect([absent(true, 19, false), absent(true, 20, false)]).toEqual(['opening', 'unknown']);
  });

  it('na lista: vale o estado da sessão, e só o que cortou o trabalho é falha', () => {
    expect(seen({ state: 'dead' })).toBe('closed');
    expect(seen({ state: 'dead', problema: 'terminal_died' })).toBe('failed');
    expect(seen({ state: 'awaiting_input' })).toBe('waiting');
    expect(seen({ state: 'working', pending_questions: 1 })).toBe('waiting');
    expect(seen({ state: 'working', problema: 'codex_limite_uso' })).toBe('working');
    expect(seen({ limited: true })).toBe('failed');
    expect(seen({ problema: 'codex_limite_uso' })).toBe('failed');
    expect(seen({ problema: 'aviso_da_lista', last_reply: 'ok' })).toBe('done');
  });

  it('parada: terminou quando já respondeu ou abriu há dois minutos; antes disso ainda não recebeu o pedido', () => {
    expect([seen({}), seen({}, 119), seen({ last_reply: ' ' })]).toEqual(['opening', 'opening', 'opening']);
    expect([seen({ last_reply: 'ok' }), seen({}, 120), seen({}, null)]).toEqual(['done', 'done', 'done']);
  });
});

describe('childRequest', () => {
  it.each(requests)('tira só a linha da filha: $name', ({ message, request }) => {
    expect(childRequest(message)).toBe(request);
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
