import { useEffect } from 'react';
import { AppState } from 'react-native';
import { viewingToggle } from '@hangar/core';
import { useServers } from '../stores/servers';

/** Com a conversa na frente e o app em uso, o servidor sabe que a pessoa está nela. Convite não informa. */
export function useViewing(serverId: string, name: string, focused: boolean): void {
  const server = useServers((s) => s.servers.find((x) => x.id === serverId && !x.invite && !x.removed));
  useEffect(() => {
    if (!server || !name || !focused) return;
    const show = viewingToggle(server, name);
    show(AppState.currentState === 'active');
    const sub = AppState.addEventListener('change', (state) => show(state === 'active'));
    return () => { sub.remove(); show(false); };
  }, [server, name, focused]);
}
