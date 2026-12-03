import { create } from 'zustand';
import type { LetteredPicks } from '@hangar/core';

/** Letras marcadas na última resposta de uma conversa e o texto que elas puseram no campo, para trocá-lo no próximo toque. */
export interface LetteredEntry { message: string; picks: LetteredPicks; composed: string }

export const useLetteredPicks = create<Partial<Record<string, LetteredEntry>>>(() => ({}));

export const letteredRoute = (serverId: string, name: string) => `${serverId}::${name}`;

/** A resposta saiu com o envio: o destaque some e o que for digitado depois não é tomado por ela. Devolve o que saiu,
 *  para voltar junto com o texto se o envio falhar. */
export function forgetLetteredPicks(serverId: string, name: string): LetteredEntry | undefined {
  const route = letteredRoute(serverId, name);
  const entry = useLetteredPicks.getState()[route];
  if (!entry) return undefined;
  useLetteredPicks.setState((s) => {
    const { [route]: _sent, ...rest } = s;
    return rest;
  }, true);
  return entry;
}

/** O envio falhou e o texto voltou ao campo: as letras voltam com ele, senão o próximo toque duplicaria a resposta. */
export function restoreLetteredPicks(serverId: string, name: string, entry: LetteredEntry): void {
  useLetteredPicks.setState({ [letteredRoute(serverId, name)]: entry });
}

/** Letras de um envio que falhou com o campo já mexido: o texto fica para o Recuperar, e elas esperam por ele. */
const parked = new Map<string, { text: string; entry: LetteredEntry }>();

export function parkLetteredPicks(serverId: string, name: string, text: string, entry: LetteredEntry): void {
  parked.set(letteredRoute(serverId, name), { text, entry });
}

/** O Recuperar trouxe o texto ao campo: as letras dele voltam, salvo se outras foram marcadas nesse meio-tempo. */
export function recoverLetteredPicks(serverId: string, name: string, text: string): void {
  const route = letteredRoute(serverId, name);
  const kept = parked.get(route);
  parked.delete(route);
  if (kept?.text === text && !useLetteredPicks.getState()[route]) restoreLetteredPicks(serverId, name, kept.entry);
}
