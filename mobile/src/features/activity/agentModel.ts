import type { AgentRun, SubagentRun } from '@hangar/core';
export { agentIdentities, matchAgentSubagent } from '@hangar/core';

export type SubagentStatus = 'running' | 'finished' | 'failed' | 'silent' | 'unknown';

export function agentModel(agent: AgentRun, sub: SubagentRun | undefined): string | undefined {
  // Registro sem modelo não comprova que o apelido pedido chegou a rodar.
  return sub ? sub.model : agent.model;
}

/** Última escrita dele, em ms. */
export const lastNews = (run: SubagentRun): number => Date.parse(run.updatedAt) || run.mtime * 1000;
/** Quando terminou ou, sem o fim gravado, a última notícia. */
export const endOrLastNews = (run: SubagentRun): number => Date.parse(run.endedAt ?? '') || lastNews(run);
/** Chamadas feitas; registro que não pôde ser lido vem zerado, e zero ali não é contagem. */
export const knownCalls = (run: SubagentRun): number | null => (run.ilegivel || run.problema ? null : run.toolCalls);

export type Outcome = 'ok' | 'failed' | 'unsure';
export const outcomeOf = (status: SubagentStatus): Outcome => (status === 'finished' ? 'ok' : status === 'failed' ? 'failed' : 'unsure');

/** Relógio da gaveta e do indicador: basta para o "há N" e para a virada a silencioso, sem redesenhar a cada segundo. */
export const SUBAGENT_CLOCK_MS = 20_000;

export function subagentStatus(detail: SubagentRun, parentRunning: boolean | null, nowMs: number): SubagentStatus {
  if (detail.state === 'running' || detail.state === 'finished' || detail.state === 'failed') return detail.state;
  if (detail.failed) return 'failed';
  if (detail.problema || detail.ilegivel) return 'unknown';
  if (detail.finished || parentRunning === false) return 'finished';
  if (parentRunning === true) return 'running';
  return nowMs - lastNews(detail) > 600000 ? 'silent' : 'running';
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
