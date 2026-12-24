import { describe, expect, it } from 'vitest';
import type { AgentRun, ChatEvent, SubagentRun } from '@hangar/core';
import { agentLine, endingText, groupFacts, lineSummary, stepText } from './agentLines';

const run = (patch: Partial<AgentRun> = {}): AgentRun => ({ id: 'c', kind: 'agent', description: 'Conferir', running: true, ts: 10, ...patch });
const sub = (patch: Partial<SubagentRun> = {}): SubagentRun => ({ agentId: 's', agentType: 'Explore', prompt: null, startedAt: '', updatedAt: '', mtime: 1,
  toolCalls: 9, tools: [], recent: ['a', 'b', 'c', 'd'].map((target) => ({ name: 'REPL', target })), lastText: '', ...patch });
const line = (options: { run?: AgentRun; sub?: SubagentRun; running?: boolean; results?: ChatEvent[] }) => agentLine({
  id: 'c', running: false, resultOf: (id) => options.results?.find((ev) => ev.tool_use_id === id), ...options });
const result = (id: string, patch: Partial<ChatEvent> = {}): ChatEvent => ({ id: `r-${id}`, kind: 'tool_result', tool_use_id: id, ts: 83, result: '', ...patch });

it('a ação diz o arquivo, o comando enxuto ou o script', () => {
  expect(stepText('Read', '/repo/src/app.rs')).toMatch(/ app\.rs$/);
  expect(stepText('Bash', 'cd /repo && cargo check 2>&1 | tail -5')).toBe('cargo check');
  expect(stepText('REPL', 'Lê os\n testes')).toBe('Lê os testes');
});

it('a conclusão é uma frase, nunca dado cru nem markdown', () => {
  expect(endingText('## Resultado\n\nA **pílula** só aparece com `footer`. Depois some.')).toBe('A pílula só aparece com footer.');
  expect(endingText('[Guia](https://x.dev) pronto.')).toBe('Guia pronto.');
  for (const raw of ['{"ok":true}', '[1, 2]', '```json\n{}\n```', '  ']) expect(endingText(raw), raw).toBe('');
});

describe('fase', () => {
  it('rodando mostra a última ação e guarda três, numeradas pela contagem', () => {
    const live = line({ run: run(), sub: sub(), running: true });
    expect(live).toMatchObject({ phase: 'running', calls: 9, endedAt: null, steps: [{ n: 6, text: 'b' }, { n: 7, text: 'c' }, { n: 8, text: 'd' }] });
    expect(lineSummary(live)).toBe('d');
    expect(line({ run: run({ waiting: true }), running: true }).phase).toBe('waiting');
  });

  it('a falha vence o rodando da conversa, menos o aviso de falha de antes de ele ser retomado', () => {
    expect(line({ run: run(), sub: sub({ state: 'failed' }), running: true }).phase).toBe('failed');
    const launched = result('c', { ts: 11, bg_agent_id: 's' });
    expect(line({ run: run({ agentId: 's' }), sub: sub({ state: 'running' }), running: true, results: [launched, result('task:s', { is_error: true })] }).phase).toBe('running');
  });

  it('de fundo, o lançamento não é o fim: vale o aviso de término', () => {
    const launched = result('c', { ts: 11, bg_agent_id: 's', result: 'Async agent launched.' });
    const background = run({ running: false, agentId: 's' });
    expect(line({ run: background, results: [launched] })).toMatchObject({ phase: 'unsure', endedAt: null });
    expect(line({ run: background, sub: sub({ lastText: 'Achei. Resto.' }), results: [launched, result('task:s')] }))
      .toMatchObject({ phase: 'done', endedAt: 83, ending: 'Achei.' });
    expect(line({ run: background, results: [launched, result('task:s', { is_error: true, result: '\nlimite de uso\nlog' })] }))
      .toMatchObject({ phase: 'failed', ending: 'limite de uso' });
  });

  it('no Codex, o resultado da chamada só confirma o lançamento: vale o fim da lista, e a recusa encerra', () => {
    const spawn: ChatEvent = { id: 'e', kind: 'tool_use', tool_use_id: 'c', tool_name: 'spawn_agent', ts: 10 };
    const codex = (launched: ChatEvent, found?: SubagentRun) => agentLine({ id: 'c', call: spawn, run: run({ running: false }), sub: found, running: false,
      resultOf: (id) => (id === 'c' ? launched : undefined) });
    expect(codex(result('c', { ts: 11 }))).toMatchObject({ phase: 'unsure', endedAt: null });
    expect(codex(result('c', { ts: 11 }), sub({ state: 'finished', endedAt: '1970-01-01T00:01:23Z' }))).toMatchObject({ phase: 'done', endedAt: 83 });
    expect(codex(result('c', { ts: 11, is_error: true, result: 'sem vaga' }))).toMatchObject({ phase: 'failed', endedAt: 11, ending: 'sem vaga' });
  });
});

it('o tempo do grupo vai do primeiro começo ao último fim e some quando falta algum', () => {
  const ended = (ts: number, patch: Partial<AgentRun> = {}, is_error = false) => line({ run: run({ running: false, ...patch }), sub: sub(), results: [result('c', { ts, is_error })] });
  const lines = [ended(20), ended(83, { ts: 12 }, true)];
  expect(groupFacts(lines)).toEqual({ seconds: 73, calls: 18, done: 1, failed: 1 });
  expect(groupFacts([...lines, line({ run: run({ running: false }) })])).toMatchObject({ seconds: null, calls: null });
});
