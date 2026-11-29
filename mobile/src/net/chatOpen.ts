import type { EventoDiag } from '@hangar/core';

// O `chat.opened` sai do adaptador do SSE, que só vê o endereço: quem abre a conversa entrega o resto por aqui.
let pending: Partial<EventoDiag> | undefined;

/** `fields` vale só para a conexão criada dentro de `open`. */
export function openingChat<T>(fields: Partial<EventoDiag>, open: () => T): T {
  pending = fields;
  try { return open(); } finally { pending = undefined; }
}

export function takeChatOpenFields(): Partial<EventoDiag> | undefined {
  const fields = pending;
  pending = undefined;
  return fields;
}
