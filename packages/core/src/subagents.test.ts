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

  const shell = (id: string, command: string, key = 'command'): ChatEvent =>
    ({ id, kind: 'tool_use', tool_name: 'Bash', tool_use_id: id, tool_input: { [key]: command }, ts: 10 }) as unknown as ChatEvent;

  it('sem a ferramenta, o comando do hangar-send vale igual, com o nome que a saída dá', () => {
    const asked = shell('a', "~/.local/bin/hangar-send --new procurar-furos /tmp --provider codex --model gpt-6 --conta 'casa' --como-subagente --prompt 'x'");
    expect(subagentCalls([asked])).toEqual([
      { eventId: 'a', name: 'procurar-furos', provider: 'codex', model: 'gpt-6', account: 'casa', ts: 10, opened: false, later: 0 },
    ]);
    expect(subagentCalls([asked, result('a', 'sessão criada: procurar-furos-2 (/tmp) [codex]')])[0]).toMatchObject({ name: 'procurar-furos-2', opened: true });
    expect(subagentCalls([asked, result('a', 'erro', true)])).toEqual([]);
    expect(subagentCalls([shell('b', 'CP_X=1 hangar-send --new "furos" --conta auto \\\n  --como-subagente', 'cmd')])[0]).toMatchObject({ name: 'furos', account: null });
  });

  it('a saída sem "sessão criada" não abriu ninguém, mesmo sem erro e com um nome em JSON', () => {
    const asked = shell('a', 'hangar-send --new x --como-subagente 2>&1 | tail -3');
    expect(subagentCalls([asked])[0].name).toBe('x');
    for (const answer of ['erro: já existe uma sessão com esse nome', '{"name": "x"}', '']) expect(subagentCalls([asked, result('a', answer)]), answer).toEqual([]);
  });

  it('o comando que foi para o segundo plano segue abrindo, com o nome pedido até a saída dizer outro', () => {
    const asked = shell('a', 'hangar-send --new x --como-subagente');
    const after = (answer: string) => subagentCalls([asked, result('a', answer)]).map((c) => [c.name, c.opened]);
    expect(after('Command running in background with ID: b1. Output is being written to: /tmp/o')).toEqual([['x', false]]);
    expect(after('Process running with session ID 7\nOutput:\n')).toEqual([['x', false]]);
    expect(after('Process running with session ID 7\nOutput:\nsessão criada: x-2 (/tmp)')).toEqual([['x-2', true]]);
  });

  it.each([
    '(cd /repo && hangar-send --new x --como-subagente)',
    'id=$(hangar-send --new x --como-subagente)',
    'timeout 900 hangar-send --new x --como-subagente',
    'for n in 1; do hangar-send --new x --como-subagente; done',
  ])('é pedido: %s', (command) => {
    expect(subagentCalls([shell('a', command)]).map((c) => c.name)).toEqual(['x']);
  });

  it('com mais de uma sessão no comando, só a do subagente', () => {
    const asked = shell('a', 'hangar-send --new a && hangar-send --new b --como-subagente');
    const both = 'sessão criada: a (/tmp) — fala com ela\nsessão criada: b (/tmp) — fala com ela';
    expect([subagentCalls([asked]), subagentCalls([asked, result('a', both)])].map((calls) => calls.map((c) => c.name))).toEqual([['b'], ['b']]);
    expect(subagentCalls([asked, result('a', both.replace(': b', ': b-2'))])[0].name).toBe('b-2');
    expect(subagentCalls([asked, result('a', 'sessão criada: a (/tmp)\nerro: recusada')])).toEqual([]);
  });

  it.each([
    'rg -n "hangar-send --new <nome> --como-subagente" crates',
    'git commit -m "docs: hangar-send --new x --como-subagente; hangar-send --new y --como-subagente"',
    "echo 'a && hangar-send --new x --como-subagente'",
    '# hangar-send --new x --como-subagente',
    'hangar-send --new x; echo --como-subagente',
    'hangar-send --help | grep -- --como-subagente',
    'hangar-send --new --como-subagente',
  ])('não é pedido: %s', (command) => {
    expect(isSubagentAsk(shell('a', command))).toBe(false);
  });

  it('conta quantas chamadas depois reusaram o nome', () => {
    const open = (id: string, nome: string) => call(id, { nome, subagent: true });
    expect(subagentCalls([open('a', 'rever'), open('b', 'buscar'), open('c', 'rever')]).map((c) => c.later)).toEqual([1, 0, 0]);
  });
});

describe('subagentRowOf', () => {
  const renamed = { name: 'conferir', opened_as: 'rever' };
  const found = (rows: { name: string; opened_as?: string }[], name: string) => [0, 1].map((later) => subagentRowOf(rows, { name, later })?.name);

  it('acha pelo nome atual e, no que mudou de nome, pelo nome com que abriu', () => {
    expect(found([renamed, { name: 'buscar' }], 'buscar')).toEqual(['buscar', undefined]);
    expect(found([renamed], 'rever')).toEqual(['conferir', undefined]);
    // O nome atual de quem mudou não é o da chamada.
    expect(found([renamed], 'conferir')).toEqual([undefined, undefined]);
  });

  it('no nome reusado, a sessão viva é da chamada mais nova e a anterior só tem a que mudou de nome', () => {
    expect(found([{ name: 'rever' }], 'rever')).toEqual(['rever', undefined]);
    expect(found([renamed, { name: 'rever' }], 'rever')).toEqual(['rever', 'conferir']);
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
