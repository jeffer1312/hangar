import type { AggSession } from '@hangar/core';
import { useAparencia } from '../../stores/aparencia';
import { useServerIdents } from '../../stores/serverIdents';
import { useSessions } from '../../stores/sessions';
import { listedRows } from '../bench/listedSessions';
import { hideLinkedChildren } from './sessionSections';

const NO_ROWS: AggSession[] = [];

/** As sessões que as listas mostram, com as filhas em "Ocultas" quando a pessoa escolheu. `enabled` falso não assina
 *  a lista: troca de estado das sessões não redesenha quem está fechado. */
export function useListedRows(enabled = true): AggSession[] {
  const hideChildren = useAparencia((s) => s.hideChildSessions);
  const idents = useServerIdents();
  return useSessions((s) => (enabled ? hideLinkedChildren(listedRows(s.rows), hideChildren, idents) : NO_ROWS));
}
