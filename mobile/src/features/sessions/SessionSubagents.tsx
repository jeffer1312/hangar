import type { ReactNode } from 'react';
import { subagentsCountLabel, type AggSession } from '@hangar/core';
import { useSessionSubagents } from '../../stores/openSubagents';

/** Para listas que desenham várias sessões num componente só: cada uma resolve a própria conta de subagentes e de filhas.
 *  `label` já vem com a vírgula, pronto para somar ao rótulo do leitor de tela (a marca é decorativa). */
export function SessionSubagents({ session, children }: { session: AggSession; children: (shown: AggSession & { helper?: string }, label: string) => ReactNode }) {
  const { subagents, shown, childrenText } = useSessionSubagents(session);
  return children(shown, `${subagents ? `, ${subagentsCountLabel(subagents.count)}` : ''}${childrenText}`);
}
