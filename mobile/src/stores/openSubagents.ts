import { useMemo } from 'react';
import { create } from 'zustand';
import { useShallow } from 'zustand/react/shallow';
import { subagentsRunning, type AggSession, type OpenSubagents, type SubagentsRunning } from '@hangar/core';

type Identity = { serverId: string; name: string };
type Row = Identity & Pick<AggSession, 'subagents_running' | 'subagents_since'> & { state?: AggSession['state'] | null };

const keyOf = ({ serverId, name }: Identity) => `${serverId}::${name}`;
const CLOSED = { loaded: false, count: 0, since: null as number | null };

/** O que cada conversa aberta sabe dos seus subagentes, pela identidade da sessão. */
export const useOpenSubagents = create<{ byKey: Record<string, OpenSubagents> }>(() => ({ byKey: {} }));

/** A conversa publica o que sabe; `null` ao fechar devolve a linha à lista. */
export function publishOpenSubagents(session: Identity, open: OpenSubagents | null) {
  const key = keyOf(session);
  const { byKey } = useOpenSubagents.getState();
  const was = byKey[key];
  if (!open) {
    if (!was) return;
    const { [key]: _closed, ...rest } = byKey;
    useOpenSubagents.setState({ byKey: rest });
    return;
  }
  if (was && was.loaded === open.loaded && was.count === open.count && was.since === open.since) return;
  useOpenSubagents.setState({ byKey: { ...byKey, [key]: { loaded: open.loaded, count: open.count, since: open.since } } });
}

/** Subagentes de uma sessão da lista: com a conversa dela aberta e carregada vale a conta da conversa, como no
 *  desktop. `shown` é a sessão com a conta já resolvida, para a marca desenhar o mesmo número. */
export function useSessionSubagents<T extends Row>(session: T): { subagents: SubagentsRunning | null; shown: T } {
  const open = useOpenSubagents(useShallow((st) => st.byKey[keyOf(session)] ?? CLOSED));
  const { state, subagents_running: listCount, subagents_since: listSince } = session;
  const subagents = useMemo(() => subagentsRunning({ state, subagents_running: listCount, subagents_since: listSince }, open),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- só os campos lidos
    [state, listCount, listSince, open.loaded, open.count, open.since]);
  const count = subagents?.count ?? 0;
  const since = subagents?.since ?? null;
  const shown = useMemo(() => count === (session.subagents_running ?? 0) && since === (session.subagents_since ?? null)
    ? session : { ...session, subagents_running: count, subagents_since: since ?? undefined },
  [session, count, since]);
  return { subagents, shown };
}
