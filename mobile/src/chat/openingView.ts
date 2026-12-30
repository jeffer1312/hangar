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

// Um recado de filha ou de vigia abre turno de falas internas, e sem o que veio antes não dá para saber quais: a lista começa na
// primeira mensagem do dono. Sem recado, o turno é quase sempre do dono, também quando a mensagem dele ficou para trás.
function firstCertain(tail: ChatEvent[], liveChildren: ReadonlySet<string>): number {
  const children = collectKnownCoordinationChildren(tail, liveChildren);
  const opens = tail.filter((ev) => ev.kind === 'user_msg' && !ev.id.startsWith('queued-'));
  const owner = opens.filter((ev) => classifyCoordinationPeer(ev.text ?? '', children) === null);
  return owner.length === opens.length ? 0 : tail.indexOf(owner[0]);
}

/** O que a lista desenha com só o fim da conversa: o mesmo que a tela tira da cauda inteira, sem tocar no store. */
export function openingView(tail: ChatEvent[], input: { pending: PendingMsg[]; serverQueue: QueuePanel | null; provider: Provider | null;
  hiddenChildren: ReadonlySet<string> | null }): OpeningView | null {
  const from = input.hiddenChildren ? firstCertain(tail, input.hiddenChildren) : 0;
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
