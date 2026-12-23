import { agruparSessoes, headerTag, isFallenSession, isOrq, shownState, sortSessions, ticketCode, waitsForUser, type AggSession, type GlobalGroup, type GroupBy, type GroupTag, type GrupoSessoes } from '@hangar/core';
import { placeOutside } from './outsideRows';
import { pickKey } from '../pair/groupPairs';
import * as m from '@hangar/core/src/paraglide/messages';
import { sortByOrder } from './manualOrder';

export interface SessionSection {
  id: string;
  label: string;
  color: string | null;
  total: number;
  collapsed: boolean;
  data: AggSession[];
  // cabeçalho do bloco de grupo, na chave `<servidor>::<nome>` do primeiro membro
  heads: ReadonlyMap<string, GroupHead>;
  // grupo de cada membro mostrado, na mesma chave; `last` fecha a linha do grupo
  rowGroups: ReadonlyMap<string, RowGroup>;
  // código do ticket do grupo de quem subiu para o topo, na mesma chave: fora do bloco, é o que diz de quem a sessão é
  liftedCodes: ReadonlyMap<string, string>;
}

export type GroupHead = {
  id: string; label: string; machines: number; size: number; awaiting: number; collapsed: boolean;
  // `gid` escolhe a cor automática; `code` é o código do ticket da tarefa, que sai do começo dos nomes
  gid: string; tag: GroupTag | null; code: string | null;
  // linhas do grupo nesta lista, inclusive as escondidas pelo recolhido e as que subiram para o topo
  members: AggSession[];
};
export type GroupLook = Pick<GroupHead, 'gid' | 'tag' | 'code'>;
/** Aparência do grupo com as linhas dele na lista de onde foi calculada. */
export type ListGroup = GroupLook & { members: AggSession[] };
export type RowGroup = { head: GroupHead; last: boolean };
/** O trecho da linha do grupo numa sessão: `last` fecha; `through` só passa ao lado da sessão de fora no meio do bloco. */
export type GroupLine = 'member' | 'last' | 'through';

// Seção do topo e bloco de grupo valem em qualquer modo de agrupar.
export const sessionGroupKey = (mode: GroupBy, id: string) => id.startsWith('state:') || id.startsWith('pair:') ? id : `${mode}:${id}`;

/** Aparência de um grupo pelas linhas dele: gid da cor automática, etiqueta do cabeçalho e código do ticket. A lista,
 * a barra do tablet e o cartão do grupo leem daqui. */
export function groupLookOf(list: AggSession[], identities: ReadonlyMap<string, string>, fallbackKey: string): GroupLook {
  return {
    gid: list.find((x) => x.pair_gid)?.pair_gid ?? fallbackKey,
    tag: headerTag(list, identities),
    code: ticketCode(list.map((x) => x.pair_task?.trim()).find(Boolean)),
  };
}

/** Por qual membro a etiqueta do grupo é gravada: nenhum em grupo `orq`; senão o primeiro de máquina própria
 *  (fora convite) que não é de fora nem só de leitura. Espelha o `editable` do cabeçalho do nativo. */
export function groupTagEditor(members: readonly AggSession[], own: ReadonlySet<string>): AggSession | null {
  if (members.some(isOrq)) return null;
  return members.find((x) => own.has(x.serverId) && !x.outside && x.guest_kind !== 'pair') ?? null;
}

const NO_IDENTITIES: ReadonlyMap<string, string> = new Map();
const rowKey = (r: AggSession) => pickKey(r.serverId, r.name);
/** Linha de filha recolhida em "Ocultas" pela opção do Beta. Só deste aparelho: o servidor não sabe dela. */
type ListRow = AggSession & { hiddenAsChild?: boolean };
const isListed = (r: AggSession) => r.state !== 'dead' || isFallenSession(r);
// Por mapa também: cada tela montada tem o seu, e com um só elas se refazem sem fim.
const childrenHidden = new WeakMap<readonly AggSession[], WeakMap<ReadonlyMap<string, string>, AggSession[]>>();
// Por linha: a mesma filha devolve a mesma cópia, e o `memo` da linha continua valendo entre atualizações.
const hiddenChild = new WeakMap<AggSession, ListRow>();
function asHiddenChild(r: AggSession): ListRow {
  const known = hiddenChild.get(r) ?? { ...r, hiddenAsChild: true };
  hiddenChild.set(r, known);
  return known;
}

/** Com a opção ligada, marca as filhas cuja mãe está na lista, desta ou de outra máquina (`linked_by` = `<máquina>::<mãe>`,
 *  com o nome dado por `idents`). Sem a mãe à vista, ou esperando a pessoa, a filha fica no lugar dela.
 *  Memoizado: serve dentro de um seletor do store. */
export function hideLinkedChildren(rows: AggSession[], on: boolean, idents: ReadonlyMap<string, string> = NO_IDENTITIES): AggSession[] {
  if (!on) return rows;
  const byIdents = childrenHidden.get(rows) ?? new WeakMap<ReadonlyMap<string, string>, AggSession[]>();
  const known = byIdents.get(idents);
  if (known) return known;
  const shown = new Set(rows.filter(isListed).flatMap((r) => [rowKey(r), pickKey(idents.get(r.serverId) ?? r.serverId, r.name)]));
  const isChild = (r: AggSession) => !!r.linked_by && !waitsForUser(r) && !r.owner_ask
    && shown.has(r.linked_by.includes('::') ? r.linked_by : pickKey(r.serverId, r.linked_by));
  const marked = rows.map((r) => (isChild(r) ? asHiddenChild(r) : r));
  const out = marked.some((r, i) => r !== rows[i]) ? marked : rows;
  childrenHidden.set(rows, byIdents.set(idents, out));
  return out;
}

/** As linhas como o servidor as manda, sem a opção do Beta: a ordem gravada vale com ela ligada ou não. */
export const withoutHiddenChildren = (rows: readonly AggSession[]): AggSession[] => rows.map((r: ListRow) => (r.hiddenAsChild ? { ...r, hiddenAsChild: false } as ListRow : r));

export const isHiddenRow = (r: ListRow) => !!r.hidden_from_list || !!r.hiddenAsChild;
export const shownRow = (r: ListRow): ListRow => (isHiddenRow(r) ? { ...r, hidden_from_list: false, hiddenAsChild: false } : r);

/** Grupo de cada linha (chave `pickKey`), calculado uma vez por lista: as linhas dele em `rows` que a lista mostra
 *  (`listedRows`), gid, etiqueta e código. Grupo sem nenhuma dessas linhas não entra; as linhas de um grupo dividem o
 *  mesmo objeto. Só as mostradas contam para a etiqueta bater com a do seletor, que monta o bloco sem `looks`. */
export function groupLooks(rows: readonly AggSession[], groups: readonly GlobalGroup[], identities: ReadonlyMap<string, string>): Map<string, ListGroup> {
  const byKey = new Map(listedRows(rows).liveRows.map((r) => [rowKey(r), r]));
  const out = new Map<string, ListGroup>();
  for (const g of groups) {
    const members = g.members.flatMap((mb) => (mb.kind === 'here' ? byKey.get(pickKey(mb.server, mb.name)) ?? [] : []));
    if (!members.length) continue;
    const group: ListGroup = { ...groupLookOf(members, identities, g.key), members };
    for (const r of members) out.set(rowKey(r), group);
  }
  return out;
}

/** O que fazer com as linhas ocultas (`isHiddenRow`): cada tela escolhe, nenhuma herda sem querer.
 *  `collapsed`/`expanded`: seção "Ocultas (N)" no fim (lista, seletor); `exclude`: fora (barra do tablet). */
export type HiddenRows = 'collapsed' | 'expanded' | 'exclude';
export const HIDDEN_SECTION_ID = 'hidden';
export const WAITING_SECTION_ID = 'state:awaiting_input';
const NO_ORDER: ReadonlyMap<string, number> = new Map();

// O grupo é um bloco só, com os membros de todas as máquinas, onde o primeiro deles cairia na lista.
// Recolhido, o bloco guarda só o primeiro membro, que carrega o cabeçalho.
// Quem sobe (`lifted`) sai depois de o lugar do bloco estar decidido: subir e voltar não mexe em mais ninguém.
function gatherGroups(sections: GrupoSessoes[], groupOf: ReadonlyMap<string, GlobalGroup>, collapsedGroups: ReadonlySet<string>, identities: ReadonlyMap<string, string>, lifted: (r: AggSession) => boolean, looks?: ReadonlyMap<string, ListGroup>) {
  const heads = new Map<string, GroupHead>();
  const rowGroups = new Map<string, RowGroup>();
  const liftedCodes = new Map<string, string>();
  const members = new Map<GlobalGroup, AggSession[]>();
  for (const s of sections) for (const r of s.sessions) {
    const g = groupOf.get(rowKey(r));
    if (g) members.set(g, [...members.get(g) ?? [], r]);
  }
  const placed = new Set<GlobalGroup>();
  const out = sections.map((s) => ({ ...s, sessions: s.sessions.flatMap((r) => {
    const g = groupOf.get(rowKey(r));
    if (!g) return lifted(r) ? [] : [r];
    if (placed.has(g)) return [];
    placed.add(g);
    const list = members.get(g)!;
    // máquinas das linhas mostradas, mais as sem conexão aqui
    const machines = new Set([...list.map((x) => `here:${x.serverId}`), ...g.members.flatMap((mb) => mb.kind === 'missing' ? [`id:${mb.server_id}`] : [])]).size;
    const id = `pair:${g.key}`;
    const collapsed = collapsedGroups.has(id);
    const awaiting = list.filter((x) => shownState(x) === 'awaiting_input').length;
    const { gid, tag, code } = looks?.get(rowKey(r)) ?? groupLookOf(list, identities, g.key);
    if (code) for (const x of list) if (lifted(x)) liftedCodes.set(rowKey(x), code);
    const inBlock = list.filter((x) => !lifted(x));
    if (!inBlock.length) return [];
    const head: GroupHead = { id, label: g.label, machines, size: list.length, awaiting, collapsed, gid, tag, code, members: list };
    heads.set(rowKey(inBlock[0]), head);
    const shown = collapsed ? [inBlock[0]] : inBlock;
    shown.forEach((x, i) => rowGroups.set(rowKey(x), { head, last: i === shown.length - 1 }));
    return shown;
  }) }));
  return { sections: out, heads, rowGroups, liftedCodes };
}

/** Linhas que a lista mostra fora de "Ocultas" (`liveRows`), as vivas (`allLive`) e quem fica oculta. */
function listedRows(rows: readonly AggSession[], keep?: string) {
  // A que o sistema derrubou fica, com Reabrir e Dispensar; as outras mortas saem.
  const allLive = rows.filter(isListed);
  // A sessão de fora acompanha a do par: some e volta junto com ela. `keep` (a aberta) fica no lugar,
  // e sendo de fora leva a do par, onde ela se encaixa; as outras de fora do mesmo par ficam com ela.
  const hiddenKeys = new Set(allLive.filter(isHiddenRow).map(rowKey));
  const anchorKey = (r?: AggSession) => r?.outside && pickKey(r.outside.localServerId, r.outside.localSession);
  const kept = new Set([keep, anchorKey(allLive.find((r) => rowKey(r) === keep))]);
  const isHidden = (r: AggSession) => {
    const anchor = anchorKey(r);
    return (hiddenKeys.has(rowKey(r)) && !kept.has(rowKey(r))) || (!!anchor && hiddenKeys.has(anchor) && !kept.has(anchor));
  };
  const liveRows = hiddenKeys.size ? allLive.filter((r) => !isHidden(r)) : allLive;
  return { allLive, isHidden, liveRows };
}

// `looks`: a aparência já calculada pela tela (`groupLooks`); sem ela, cada bloco calcula a sua.
// `order`: posições da ordem manual (`orderRanks`); com ela não há "Trabalhando" e cada seção segue a ordem.
// `waitingOnTop`: quem espera a pessoa sobe para uma seção no topo, nas duas ordens; sem ela, fica no lugar.
export function buildSessionSections(rows: AggSession[], hiddenRows: HiddenRows, mode: GroupBy, search: string, collapsedGroups: ReadonlySet<string>, preferredServerId?: string, pairGroups: GlobalGroup[] = [], keep?: string, identities: ReadonlyMap<string, string> = NO_IDENTITIES, looks?: ReadonlyMap<string, ListGroup>, order?: ReadonlyMap<string, number> | null, waitingOnTop = true): SessionSection[] {
  const { allLive, isHidden, liveRows } = listedRows(rows, keep);
  const live = new Set(liveRows.map(rowKey));
  const groupOf = new Map<string, GlobalGroup>();
  for (const g of pairGroups) {
    // membro morto não aparece na lista, então não conta para formar o bloco
    const here = g.members.filter((mb): mb is Extract<typeof mb, { kind: 'here' }> => mb.kind === 'here' && live.has(pickKey(mb.server, mb.name)));
    if (here.length > 1) for (const mb of here) groupOf.set(pickKey(mb.server, mb.name), g);
  }
  const matches = (r: AggSession) => !search || r.name.toLowerCase().includes(search) || (r.cwd ?? '').toLowerCase().includes(search);
  // achar um membro traz o grupo inteiro
  const found = new Set(liveRows.filter(matches).flatMap((r) => groupOf.get(rowKey(r)) ?? []));
  const visible = liveRows.filter((r) => {
    const g = groupOf.get(rowKey(r));
    return matches(r) || (!!g && found.has(g));
  });
  const lifted = (r: AggSession) => waitingOnTop && !r.outside && shownState(r) === 'awaiting_input';
  const sorted = (list: AggSession[]) => sortByOrder(list, order ?? NO_ORDER);
  const own = sorted(visible.filter((r) => !r.outside));
  // A pergunta no meio do turno é de quem trabalha: é nesta seção que a sessão está antes e depois da resposta.
  const inTurn = (r: AggSession) => r.state === 'working' || r.state === 'awaiting_input';
  const top = order ? [] : [{ id: 'state:working', label: m.home_sessions_working(), color: null, sessions: own.filter(inTurn) }];
  const rest = agruparSessoes(order ? own : own.filter((r) => !inTurn(r)), mode).map((g) => ({ ...g, sessions: sorted(g.sessions) }));
  // Na ordem manual os projetos também ficam pelo nome, como no nativo: o estado de uma sessão não os troca de lugar.
  if (mode === 'server' || (order && mode === 'project')) rest.sort((a, b) => a.label.localeCompare(b.label));
  else if (mode === 'project') rest.sort((a, b) => a.sessions[0].name.localeCompare(b.sessions[0].name));
  const waiting = { id: WAITING_SECTION_ID, label: m.home_sessions_awaiting(), color: null, sessions: own.filter(lifted) };
  // Na manual o resto mistura parada e trabalhando: "Prontas" não vale para ele.
  if (mode === 'none' && [waiting, ...top].some((g) => g.sessions.length)) rest[0].label = order ? m.lista_titulo() : m.home_sessions_ready();
  // Buscando, o bloco abre: o membro achado pode não ser o primeiro.
  const gathered = gatherGroups([...top, ...rest], groupOf, search ? new Set() : collapsedGroups, identities, lifted, looks);
  const groups = placeOutside([waiting, ...gathered.sections], visible.filter((r) => r.outside), mode, liveRows);
  if (mode === 'server' && preferredServerId) {
    const rank = (id: string) => id === WAITING_SECTION_ID ? 0 : id === 'state:working' ? 1 : 2;
    groups.sort((a, b) => rank(a.id) - rank(b.id)
      || Number(b.id === preferredServerId) - Number(a.id === preferredServerId) || a.label.localeCompare(b.label));
  }
  const out: SessionSection[] = groups.filter((g) => g.sessions.length).map((g) => {
    const collapsed = !!g.label && collapsedGroups.has(sessionGroupKey(mode, g.id));
    // o grupo recolhido ainda conta todos os membros, menos os que já contam no topo
    const total = g.sessions.reduce((n, r) => { const h = gathered.heads.get(rowKey(r)); return n + (h?.collapsed ? h.members.filter((x) => !lifted(x)).length : 1); }, 0);
    return { id: g.id, label: g.label, color: g.color, total, collapsed, data: collapsed ? [] : g.sessions, heads: gathered.heads, rowGroups: gathered.rowGroups, liftedCodes: gathered.liftedCodes };
  });
  if (hiddenRows !== 'collapsed' && hiddenRows !== 'expanded') return out;
  const hidden = allLive.filter((r) => isHidden(r) && matches(r));
  if (!hidden.length) return out;
  // Lista corrida de todas as máquinas, sem blocos de grupo; buscando, a seção abre como os grupos.
  const data = placeOutside([{ id: HIDDEN_SECTION_ID, label: '', color: null, sessions: sortSessions(hidden.filter((r) => !r.outside)) }],
    hidden.filter((r) => r.outside), mode, hidden)[0].sessions;
  const collapsed = hiddenRows === 'collapsed' && !search;
  return [...out, { id: HIDDEN_SECTION_ID, label: m.session_hidden_group({ n: data.length }), color: null, total: data.length,
    collapsed, data: collapsed ? [] : data, heads: new Map(), rowGroups: new Map(), liftedCodes: new Map() }];
}

/** O trecho da linha do grupo nesta posição da seção, e de que grupo; `null` fora de um bloco. */
export function groupLineOf(section: Pick<SessionSection, 'data' | 'rowGroups'>, index: number): { line: GroupLine; head: GroupHead } | null {
  const own = section.rowGroups.get(rowKey(section.data[index]));
  if (own) return { line: own.last ? 'last' : 'member', head: own.head };
  // A de fora entra logo abaixo da sessão do par: no meio do bloco a linha segue por ela até o próximo membro.
  for (let i = index; section.data[i]?.outside; i--) {
    const above = section.data[i - 1] && section.rowGroups.get(rowKey(section.data[i - 1]));
    if (above) return above.last ? null : { line: 'through', head: above.head };
  }
  return null;
}

/** Os blocos de cada seção na ordem da tela, em chaves `<servidor>::<nome>`, para mover na ordem manual: grupo é um
 *  bloco só (inclusive recolhido, e com quem subiu para o topo); "Ocultas", a seção de quem espera e as sessões de fora
 *  ficam de fora: subir não é um lugar na ordem. */
export function sectionBlocks(sections: readonly SessionSection[]): string[][][] {
  return sections.filter((s) => s.id !== HIDDEN_SECTION_ID && s.id !== WAITING_SECTION_ID).map((s) => s.data.flatMap((r) => {
    if (r.outside) return [];
    const key = rowKey(r);
    const head = s.heads.get(key);
    if (head) return [head.members.filter((x) => !x.outside).map(rowKey)];
    return s.rowGroups.has(key) ? [] : [[key]];
  }));
}
