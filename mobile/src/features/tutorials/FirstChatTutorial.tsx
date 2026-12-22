import { isOwnMachine } from '@hangar/core';
import { useSessions } from '../../stores/sessions';
import { TutorialLink } from './TutorialLink';

export function FirstChatTutorial({ serverId }: { serverId?: string }) {
  const ready = useSessions((s) => s.rows.length === 0 && s.byServer.some(({ server, loaded, error }) =>
    (!serverId || server.id === serverId) && isOwnMachine(server) && loaded && !error));
  return ready ? <TutorialLink topic="tutorial-first-chat" /> : null;
}
