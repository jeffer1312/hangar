import type { EventoDiag } from '@hangar/core';
import { holdDiagUploads } from './diagHold';

// O `chat.opened` sai do adaptador do SSE, que só vê o endereço: quem abre a conversa entrega o resto por aqui.
let pending: Partial<EventoDiag> | undefined;

/** `fields` vale só para a conexão criada dentro de `open`. */
export function openingChat<T>(fields: Partial<EventoDiag>, open: () => T): T {
  holdDiagUploads();
  pending = fields;
  try { return open(); } finally { pending = undefined; }
}

let preopen: ((serverId: string, name: string) => void) | null = null;

/** Quem navega para a conversa avisa por aqui, sem puxar o store dela. */
export function setChatPreopener(open: (serverId: string, name: string) => void): void {
  preopen = open;
}

export function preopenChat(serverId: string, name: string): void {
  preopen?.(serverId, name);
}

export function takeChatOpenFields(): Partial<EventoDiag> | undefined {
  const fields = pending;
  pending = undefined;
  return fields;
}
