import { expect, it } from 'vitest';
import type { AgentRun, SubagentRun } from '@hangar/core';
import { matchAgentSubagent, runningSubsApart, subagentParents, subagentStatus } from './agentModel';

const sub = (agentId: string, prompt: string | null, model: string) =>
  ({ agentId, prompt, model }) as unknown as SubagentRun;
const template = 'Revise o módulo abaixo seguindo o roteiro. '.repeat(12);

it('prefixo comum a dois subagentes é ambíguo e não escolhe nenhum', () => {
  const subs = [sub('a', `${template}módulo A`, 'model-a'), sub('b', `${template}módulo B`, 'model-b')];
  expect(matchAgentSubagent(subs, { id: 'tool-b', prompt: `${template}módulo B (versão do pai)` }, new Map())).toBeUndefined();
});

it('prefixo de um só subagente casa com ele', () => {
  const subs = [sub('a', `${template}módulo A`, 'model-a'), sub('x', 'outro trabalho', 'model-x')];
  expect(matchAgentSubagent(subs, { id: 'tool-a', prompt: `${template}módulo A (versão do pai)` }, new Map())?.agentId).toBe('a');
});

it('prompt só com espaços não casa nenhum subagente', () => {
  const subs = [sub('a', 'trabalho A', 'model-a')];
  expect(matchAgentSubagent(subs, { id: 'tool-a', prompt: '   \n ' }, new Map())).toBeUndefined();
});

it('subagente rodando que nenhum agente rodando mostrado representa fica à parte', () => {
  const now = Date.parse('2026-12-18T12:00:00Z');
  const run = (agentId: string) => ({ agentId, prompt: null, startedAt: '', updatedAt: new Date(now).toISOString(), mtime: 0 }) as unknown as SubagentRun;
  const agents = [{ id: 't1', running: true }, { id: 't2', running: false }, { id: 't3', running: false }] as AgentRun[];
  const matched: Record<string, SubagentRun> = { t1: run('a'), t2: run('b'), t3: run('a') };
  const parents = subagentParents(agents, (agent) => matched[agent.id]);
  // O primeiro agente casado decide: o `t3` parado não derruba o `a` do `t1`.
  expect([...parents]).toEqual([['a', true], ['b', false]]);
  const rows = ['a', 'b', 'c'].map((id) => ({ run: run(id), status: subagentStatus(run(id), parents.get(id) ?? null, now) }));
  expect(runningSubsApart(rows, new Set(['a'])).map((row) => row.run.agentId)).toEqual(['c']);
  expect(runningSubsApart(rows, new Set()).map((row) => row.run.agentId)).toEqual(['a', 'c']);
});
