import type { ChatEvent } from './types';
import { heldBack } from './conversationMedia';
import { parseImageMessage, parsePeerMessage } from './format';
import { childRequest } from './subagents';

/** As notificações de subagentes e o pedido que abriu uma sessão filha também chegam como user_msg no histórico. */
export function isOwnMessage(event: ChatEvent): boolean {
  if (event.kind !== 'user_msg' || heldBack(event)) return false;
  const text = event.text?.trim() ?? '';
  if (!text) return !!event.image_count;
  return !text.startsWith('<task-notification>') && !text.startsWith('<subagent_notification>')
    && !text.startsWith('[hangar: passagem de bastão]') && childRequest(text) === null
    && !parsePeerMessage(parseImageMessage(text)?.caption ?? text);
}
