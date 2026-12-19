import type { AgentRun, SubagentRun } from '@hangar/core';
export { agentIdentities, matchAgentSubagent } from '@hangar/core';

export type SubagentStatus = 'running' | 'finished' | 'failed' | 'silent' | 'unknown';

export function agentModel(agent: AgentRun, sub: SubagentRun | undefined): string | undefined {
  // Registro sem modelo não comprova que o apelido pedido chegou a rodar.
  return sub ? sub.model : agent.model;
}

/** Relógio da gaveta e do indicador: basta para o "há N" e para a virada a silencioso, sem redesenhar a cada segundo. */
export const SUBAGENT_CLOCK_MS = 20_000;

export function subagentStatus(detail: SubagentRun, parentRunning: boolean | null, nowMs: number): SubagentStatus {
  if (detail.state === 'running' || detail.state === 'finished' || detail.state === 'failed') return detail.state;
  if (detail.failed) return 'failed';
  if (detail.problema || detail.ilegivel) return 'unknown';
  if (detail.finished || parentRunning === false) return 'finished';
  if (parentRunning === true) return 'running';
  const updated = Date.parse(detail.updatedAt) || detail.mtime * 1000;
  return nowMs - updated > 600000 ? 'silent' : 'running';
}

/** Quem diz se o pai de cada subagente ainda roda é o primeiro agente do transcript casado com ele. */
export function subagentParents(agents: readonly AgentRun[], subOf: (agent: AgentRun) => SubagentRun | undefined): Map<string, boolean> {
  const parents = new Map<string, boolean>();
  for (const agent of agents) {
    const sub = subOf(agent);
    if (sub && !parents.has(sub.agentId)) parents.set(sub.agentId, agent.running);
  }
  return parents;
}

/** Os subagentes rodando que a gaveta lista à parte: os que nenhum agente rodando mostrado já representa. */
export function runningSubsApart<R extends { run: SubagentRun; status: SubagentStatus }>(rows: readonly R[], shownSubIds: ReadonlySet<string | undefined>): R[] {
  return rows.filter((row) => row.status === 'running' && !shownSubIds.has(row.run.agentId));
}
