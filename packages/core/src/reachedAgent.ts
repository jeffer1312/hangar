import type { ChatEvent } from './types';

/** Mensagem que chegou ao agente: encerra o que ele perguntou e abre ou segue um turno. A da fila (`queued-`), a que um hook
 *  barrou (`held:`) e o aviso guardado (`local-notice-`) só aparecem na conversa. Mesma regra do `reached_agent` do servidor. */
export function reachedAgent(event: Pick<ChatEvent, 'kind' | 'id'>): boolean {
  return event.kind === 'user_msg' && !['queued-', 'held:', 'local-notice-'].some((prefix) => event.id.startsWith(prefix));
}
