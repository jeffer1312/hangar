import { useMemo } from 'react';
import { create } from 'zustand';
import { useShallow } from 'zustand/react/shallow';
import { subagentsRunning, waitingChildrenLabel, type ActiveChildren, type AggSession, type OpenSubagents, type SubagentsRunning } from '@hangar/core';
import { useCoordinationBeta } from './coordinationBeta';

type Identity = { serverId: string; name: string };
type Row = Identity & Pick<AggSession, 'subagents_running' | 'subagents_since'> & { state?: AggSession['state'] | null };

const keyOf = ({ serverId, name }: Identity) => `${serverId}::${name}`;
const CLOSED = { loaded: false, count: 0, since: null as number | null };

/** O que cada conversa aberta sabe dos seus subagentes, pela identidade da sessão. A mesma conversa pode estar montada
 *  duas vezes: cada montagem publica com seu dono e vale a mais recente que segue aberta. */
type Publication = { owner: object; open: OpenSubagents };
export const useOpenSubagents = create<{ byKey: Record<string, readonly Publication[]> }>(() => ({ byKey: {} }));
const ANONYMOUS = {};

/** A conversa publica o que sabe; `null` ao fechar tira só a publicação de `owner` e, sem outra, devolve a linha à lista. */
export function publishOpenSubagents(session: Identity, open: OpenSubagents | null, owner: object = ANONYMOUS) {
  const key = keyOf(session);
  const { byKey } = useOpenSubagents.getState();
  const list = byKey[key] ?? [];
  const at = list.findIndex((p) => p.owner === owner);
  if (!open) {
    if (at < 0) return;
    const rest = list.filter((_, i) => i !== at);
    const { [key]: _closed, ...others } = byKey;
    useOpenSubagents.setState({ byKey: rest.length ? { ...others, [key]: rest } : others });
    return;
  }
  const was = list[at]?.open;
  if (was && was.loaded === open.loaded && was.count === open.count && was.since === open.since) return;
  const mine = { owner, open: { loaded: open.loaded, count: open.count, since: open.since } };
  useOpenSubagents.setState({ byKey: { ...byKey, [key]: at < 0 ? [...list, mine] : list.map((p, i) => i === at ? mine : p) } });
}

/** As filhas do Hangar ativas de uma sessão; morta não tem nenhuma. */
export const useActiveChildren = (session: Identity & { state?: AggSession['state'] | null }): ActiveChildren | undefined =>
  useCoordinationBeta((st) => (session.state === 'dead' ? undefined : st.activeChildren[keyOf(session)]));

/** O que o selo da marca diz das filhas, para somar ao rótulo do leitor de tela, já com a vírgula. */
export const childrenSpoken = (children: ActiveChildren | undefined): string => (children ? `, ${waitingChildrenLabel(children.count)}` : '');

/** Subagentes de uma sessão da lista: com a conversa dela aberta e carregada vale a conta da conversa, como no
 *  desktop. `shown` é a sessão com a conta já resolvida, para a marca desenhar o mesmo número, e com o selo das
 *  filhas dela. */
export function useSessionSubagents<T extends Row>(session: T): { subagents: SubagentsRunning | null; shown: T & { helper?: string }; childrenText: string } {
  const children = useActiveChildren(session);
  const helper = children?.helper;
  const open = useOpenSubagents(useShallow((st) => st.byKey[keyOf(session)]?.at(-1)?.open ?? CLOSED));
  const { state, subagents_running: listCount, subagents_since: listSince } = session;
  const subagents = useMemo(() => subagentsRunning({ state, subagents_running: listCount, subagents_since: listSince }, open),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- só os campos lidos
    [state, listCount, listSince, open.loaded, open.count, open.since]);
  const count = subagents?.count ?? 0;
  const since = subagents?.since ?? null;
  const shown = useMemo((): T & { helper?: string } => count === (session.subagents_running ?? 0) && since === (session.subagents_since ?? null) && !helper
    ? session : { ...session, subagents_running: count, subagents_since: since ?? undefined, helper },
  [session, count, since, helper]);
  return { subagents, shown, childrenText: childrenSpoken(children) };
}
