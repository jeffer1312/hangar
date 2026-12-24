import { shownState } from './format';
import * as m from './paraglide/messages';
import { CREATE_SESSION_PROVIDERS } from './sessionOptions';
import type { AggSession } from './types';

type LinkRow = Pick<AggSession, 'name' | 'linked_by'> & { serverId?: string };

/** Filhas ligadas a `parent`. `linked_by` é um nome local: o servidor é conferido quando os dois lados o têm;
 *  lista de um servidor só (sem `serverId`) passa direto. */
export function linkedChildren<T extends LinkRow>(rows: readonly T[], parent: { serverId?: string; name: string }): T[] {
  return rows
    .filter(r => r.linked_by === parent.name
      && (parent.serverId === undefined || r.serverId === undefined || r.serverId === parent.serverId))
    .sort((a, b) => a.name.localeCompare(b.name));
}

/** A marca de uma sessão: motor GPT pelo Claude Code roda o modelo da OpenAI, e o logo é o dele. */
export function agentGlyph({ provider, engine }: Pick<AggSession, 'provider' | 'engine'>): AggSession['provider'] {
  return provider === 'claude' && engine && /gpt|openai|codex/i.test(engine) ? 'codex' : provider;
}

/** Filhas ativas de uma sessão. `helper` é o selo da marca dela: o agente das filhas, ou `bot` para filha do Claude e
 *  para agentes diferentes juntos (`chrome::Helper` no desktop). */
export interface ActiveChildren { count: number; helper: string }

type ActiveRow = LinkRow & Pick<AggSession, 'state' | 'awaiting_reply' | 'provider' | 'engine'> & { serverId: string };

/** Filhas que trabalham ou esperam resposta, por pai (`<serverId>::<nome>`). A de outra máquina aponta para
 *  `<máquina>::<pai>`, com o nome da máquina na rede, que `idents` dá por `serverId`. */
export function activeChildrenByParent(rows: readonly ActiveRow[], idents: ReadonlyMap<string, string> = new Map()): Record<string, ActiveChildren> {
  const out: Record<string, ActiveChildren> = {};
  const counted = new Set<string>();
  for (const row of rows) {
    const state = shownState(row);
    if (!row.linked_by || (state !== 'working' && state !== 'awaiting_input')) continue;
    const at = row.linked_by.lastIndexOf('::');
    const machine = row.linked_by.slice(0, Math.max(at, 0));
    const name = at < 0 ? row.linked_by : row.linked_by.slice(at + 2);
    // A mesma máquina pode estar salva duas vezes, e a linha à vista é a de qualquer uma delas.
    const servers = at < 0 ? [row.serverId] : [...idents].filter(([serverId, ident]) => ident === machine || serverId === machine).map(([serverId]) => serverId);
    const glyph = agentGlyph(row);
    const helper = glyph && glyph !== 'claude' && CREATE_SESSION_PROVIDERS.includes(glyph) ? glyph : 'bot';
    for (const serverId of servers) {
      const parent = `${serverId}::${name}`;
      const child = `${parent}\0${idents.get(row.serverId) ?? row.serverId}::${row.name}`;
      if (counted.has(child)) continue;
      counted.add(child);
      const kept = out[parent];
      out[parent] = { count: (kept?.count ?? 0) + 1, helper: !kept || kept.helper === helper ? helper : 'bot' };
    }
  }
  return out;
}

export const waitingChildrenLabel = (count: number): string =>
  count === 1 ? m.coord_row_waiting_one() : m.coord_row_waiting_many({ n: count });

/** Filhas concluídas: só `idle` conta. */
export function linkedChildrenDone(children: readonly Pick<AggSession, 'state'>[]): number {
  return children.filter(c => c.state === 'idle').length;
}
