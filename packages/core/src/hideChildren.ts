// A escolha de esconder as sessões filhas, a mesma em todas as máquinas e aparelhos: cada servidor a guarda e a manda no
// evento `hide_children` da lista.
import { apiFetchForServer } from './api';
import type { Server } from './servers';

export interface HideChildrenChoice {
  /** Alguém já escolheu; antes disso cada aparelho segue com a que tinha. */
  configured: boolean;
  enabled: boolean;
  /** Cresce a cada escolha: entre as que vêm de máquinas diferentes vale a maior. */
  stamp: number;
}

export function parseHideChildren(data: unknown): HideChildrenChoice | null {
  let value = data;
  if (typeof value === 'string') {
    try { value = JSON.parse(value); } catch { return null; }
  }
  if (!value || typeof value !== 'object') return null;
  const { configured, enabled, stamp } = value as Record<string, unknown>;
  if (typeof configured !== 'boolean' || typeof enabled !== 'boolean' || typeof stamp !== 'number') return null;
  return { configured, enabled, stamp };
}

/** `ifAbsent`: a escolha que o aparelho já tinha, que não pisa em outra. `known`: o maior carimbo que ele já viu, para a
 *  escolha nova passar à frente mesmo com o relógio do servidor atrasado. Devolve a que ficou valendo. */
export async function putHideChildren(server: Server, enabled: boolean, { ifAbsent = false, known = 0 } = {}): Promise<HideChildrenChoice> {
  const data = await apiFetchForServer<unknown>(server, '/api/hide-children', {
    method: 'PUT',
    body: JSON.stringify({ enabled, if_absent: ifAbsent, known }),
  });
  const choice = parseHideChildren(data);
  if (!choice) throw new Error('hide_children_invalid_payload');
  return choice;
}
