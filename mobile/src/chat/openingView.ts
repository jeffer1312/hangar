import { agentIdentities, classifyCoordinationPeer, collectKnownCoordinationChildren, createActivityFolder, currentQueuePanel } from '@hangar/core';
import type { AgentRun, ChatEvent, Provider, QueuePanel } from '@hangar/core';
import { reconcilePending, type PendingMsg } from './pending';

export interface OpeningView {
  events: ChatEvent[];
  pending: PendingMsg[];
  queuePanel: QueuePanel;
  agentRuns: AgentRun[];
  agentesRodando: AgentRun[];
}

// O recado de filha ou de vigia não serve de começo: se as falas dele são internas depende do turno anterior.
export function firstOwnerMessage(tail: ChatEvent[]): number {
  const children = collectKnownCoordinationChildren(tail, new Set());
  return tail.findIndex((ev) => ev.kind === 'user_msg' && !ev.id.startsWith('queued-') && classifyCoordinationPeer(ev.text ?? '', children) === null);
}

/** O que a lista desenha com só o fim da conversa: o mesmo que a tela tira da cauda inteira, sem tocar no store. */
export function openingView(tail: ChatEvent[], input: { pending: PendingMsg[]; serverQueue: QueuePanel | null; provider: Provider | null;
  hidesInternal: boolean }): OpeningView | null {
  // Só quem abriu o turno diz se as falas dele são internas: sem a mensagem que o abriu, elas apareceriam para sumir em seguida.
  const from = input.hidesInternal ? firstOwnerMessage(tail) : 0;
  const events = from > 0 ? tail.slice(from) : tail;
  if (from < 0 || !events.length) return null;
  const folder = createActivityFolder();
  folder.reset(events);
  const ids = agentIdentities(events);
  const agentRuns = folder.snapshot().agents.map((agent) => ({ ...agent, agentId: agent.agentId ?? (input.provider === 'codex' ? undefined : ids.get(agent.id)) }));
  const order = new Map(events.map((ev, i) => [ev.id, i]));
  return {
    events, agentRuns,
    pending: events.reduce((left, ev) => reconcilePending(left, ev, order), input.pending),
    queuePanel: currentQueuePanel(input.serverQueue, events),
    // No Codex quem diz que o agente roda é o estado ao vivo, que só chega depois da cauda inteira.
    agentesRodando: input.provider === 'codex' ? [] : agentRuns.filter((agent) => agent.running),
  };
}
