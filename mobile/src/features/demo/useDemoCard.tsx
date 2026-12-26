import type { ChatEvent, StateEvent } from '@hangar/core';
import { isDemoBusy, isDemoReply, isDemoServer } from '../../net/demo';
import { useServers } from '../../stores/servers';
import { DemoCard } from './DemoCard';

/** O cartão do fim da conversa de exemplo; `null` em qualquer outra. */
export function useDemoCard(serverId: string, name: string, state: StateEvent | null, askOpen: boolean, last: ChatEvent | undefined) {
  const isDemo = useServers((s) => s.servers.some((x) => x.id === serverId && isDemoServer(x)));
  // Entre um passo e outro do roteiro o cartão piscaria.
  if (!isDemo || askOpen || !state || state.state === 'awaiting_input' || isDemoBusy(name)) return null;
  return <DemoCard working={state.state === 'working'} replyId={last && isDemoReply(last) ? last.id : null} />;
}
