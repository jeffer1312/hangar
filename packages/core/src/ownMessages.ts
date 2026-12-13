import type { ChatEvent } from './types';
import { parseImageMessage, parsePeerMessage } from './format';

/** As notificações de subagentes também chegam como user_msg no histórico. */
export function isOwnMessage(event: ChatEvent): boolean {
  if (event.kind !== 'user_msg' || event.id.startsWith('queued-') || event.id.startsWith('held:')) return false;
  const text = event.text?.trim() ?? '';
  if (!text) return !!event.image_count;
  return !text.startsWith('<task-notification>') && !text.startsWith('<subagent_notification>')
    && !text.startsWith('[hangar: passagem de bastão]')
    && !parsePeerMessage(parseImageMessage(text)?.caption ?? text);
}
