import { create } from 'zustand';
import type { LetteredPicks } from '@hangar/core';

/** Letras marcadas na última resposta de uma conversa e o texto que elas puseram no campo, para trocá-lo no próximo toque. */
export interface LetteredEntry { message: string; picks: LetteredPicks; composed: string }

export const useLetteredPicks = create<Record<string, LetteredEntry>>(() => ({}));

export const letteredRoute = (serverId: string, name: string) => `${serverId}::${name}`;

/** A resposta saiu com o envio: o destaque some e o que for digitado depois não é tomado por ela. */
export function forgetLetteredPicks(serverId: string, name: string): void {
  const route = letteredRoute(serverId, name);
  if (!useLetteredPicks.getState()[route]) return;
  useLetteredPicks.setState((s) => {
    const { [route]: _sent, ...rest } = s;
    return rest;
  }, true);
}
