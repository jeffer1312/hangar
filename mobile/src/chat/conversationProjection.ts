import {
  agruparConversa, asksOwner, entraNoPensamento, isCodexAgentSpawn, foldTasks, groupVisualPairsByTurn, hasOpenTasks, hiddenByQueuePanel, htmlPageFromResult,
  isAgentSpeech, isComputerRun, isHiddenInternalMessage, isHtmlRenderTool, isProgressUpdate, isSendUserFile, isSubagentAsk, reachedAgent, subagentCalls, type ChatEvent, type PensamentoTools, type QueuePanel, type SubagentCall, type VisualPair,
} from '@hangar/core';
import { accumulateFoldSummary, appendFoldSummary, foldConversation, updateFoldSummary, type ConversationRow, type FoldSummary } from './tools/fold';

/** Subagentes lançados juntos, depois que o último termina: uma linha só. Com `calls`, são os que têm sessão própria no
 *  Hangar: a linha nasce com a chamada, mesmo de um só. */
export type AgentsRow = { type: 'agents'; id: string; parts: ChatEvent[]; calls?: SubagentCall[] };
export type MessageRow = (ConversationRow | AgentsRow) & {
  dayTs?: number;
  summary?: FoldSummary;
  resultOf?: (ev: ChatEvent) => ChatEvent | null;
};
/** Cartão dos prints de antes e depois de um turno, depois da última fala do agente nele. */
export type VisualRow = { type: 'visual'; id: string; pairs: VisualPair[] };
export type ListRow = MessageRow | VisualRow;

export interface ProjectionInput {
  events: ChatEvent[];
  eventsRevision?: number;
  pref: PensamentoTools;
  merge: boolean;
  /** Terminal e Claude Desktop: toda sequência de chamadas vira grupo, mesmo com uma só. */
  everyRun?: boolean;
  tasksEnabled: boolean;
  /** Os eventos vêm sem as ferramentas (`toolFilter`): a troca refaz a lista inteira. */
  hideTools?: boolean;
  pagesEnabled: boolean;
  running: ReadonlySet<string>;
  queuePanel?: QueuePanel;
}
interface GroupState {
  mode: 'run' | 'thought' | null;
  count: number;
  first: string;
}
export interface ConversationProjection {
  events: ChatEvent[];
  revision?: number;
  config: string;
  rows: MessageRow[];
  data: MessageRow[];
  results: Map<string, ChatEvent>;
  tools: Map<string, ChatEvent[]>;
  toolRows: Map<ChatEvent, number>;
  eventRows: Map<string, number>;
  group: GroupState;
  lastDay: string;
  lastSent: number | null;
  taskEvents: ChatEvent[];
  tasks: ReturnType<typeof foldTasks>;
  taskAnchor: string | null;
  lastAnchor: string | null;
  seenIds: Set<string>;
  duplicateIds: boolean;
  /** Chamadas que esperam fora da conversa: o lote delas ainda tem alguém rodando. */
  held: ChatEvent[];
}

const isTask = (ev: ChatEvent) => ev.kind === 'tool_use' && (ev.tool_name === 'TaskCreate' || ev.tool_name === 'TaskUpdate' || ev.tool_name === 'TodoWrite');

/** Tira os eventos escondidos lendo só a cauda nova; a lista volta a mesma quando não há nenhum. */
function tailFilter(hidden: (ev: ChatEvent) => boolean): (events: ChatEvent[], revision?: number) => ChatEvent[] {
  let seen: ChatEvent[] = [];
  let seenRevision: number | undefined;
  let out: ChatEvent[] = [];
  return (events, revision) => {
    const last = seen.length - 1;
    const grew = revision !== undefined && revision === seenRevision && last >= 0 && events.length > last && events[last] === seen[last];
    const added = grew ? events.slice(seen.length) : events;
    const kept = added.filter((ev) => !hidden(ev));
    if (kept.length === added.length && (!grew || out === seen)) out = events;
    else if (!grew) out = kept;
    else if (kept.length) out = [...out, ...kept];
    seen = events;
    seenRevision = revision;
    return out;
  };
}

/** A conferência automática e as respostas `[coord-interno]`. */
export const internalReplyFilter = () => tailFilter(isHiddenInternalMessage);

/** Raciocínios e chamadas, menos o que a conversa desenha por conta própria: subagente, página, arquivo enviado, pergunta ou
 *  plano e, com a lista ligada, tarefas. */
export const toolFilter = (tasksEnabled: boolean) => tailFilter((ev) => ev.kind === 'work'
  || (ev.kind === 'thinking' && !isProgressUpdate(ev))
  || (ev.kind === 'tool_use' && !isAgentCall(ev) && !isSubagentAsk(ev) && !isHtmlRenderTool(ev.tool_name)
    && !isSendUserFile(ev) && !asksOwner(ev) && !(tasksEnabled && isTask(ev))));

/** Enquanto há passos abertos, a lista fica no fim absoluto da conversa, abaixo de mensagens e ações. */
function activeTasksSlot(rows: readonly MessageRow[]): number {
  return rows.length;
}
const visible = (ev: ChatEvent) => ev.kind === 'user_msg' ? !!ev.text || !!ev.image_count : ev.kind !== 'assistant_msg' || !!ev.text;
const resultOf = (results: Map<string, ChatEvent>) => (ev: ChatEvent) => results.get(ev.tool_use_id ?? '') ?? null;
const inQueuePanel = (ev: ChatEvent, input: ProjectionInput) => !!input.queuePanel && hiddenByQueuePanel(ev, input.queuePanel);
const isAgentCall = (ev: ChatEvent) => ev.kind === 'tool_use' && !!ev.tool_use_id
  && (ev.tool_name === 'Agent' || ev.tool_name === 'AgentSwarm' || isCodexAgentSpawn(ev.tool_name ?? ''));

// Sem sessão na tela não há de quem o subagente seja: a chamada fica no grupo comum.
const opensSubagent = (ev: ChatEvent, input: ProjectionInput) => input.pagesEnabled && !!ev.tool_use_id && isSubagentAsk(ev);

/** O lote de cada subagente, pelo id do primeiro evento dele: qualquer coisa que aparece entre dois os separa. */
function agentBatches(input: ProjectionInput) {
  const first = new Map<string, string>();
  const size = new Map<string, number>();
  const calls = new Map<string, SubagentCall>(input.pagesEnabled ? subagentCalls(input.events).map((call) => [call.eventId, call]) : []);
  const callOf = (ev: ChatEvent) => (ev.tool_use_id ? calls.get(ev.id) : undefined);
  const own = new Set<string>();
  let open: string | null = null;
  for (let i = 0; i < input.events.length; i++) {
    const ev = input.events[i];
    if (ev.kind === 'tool_result') continue;
    const hangar = !!callOf(ev);
    if (hangar || isAgentCall(ev)) {
      if (first.has(ev.tool_use_id!)) continue;
      if (open && own.has(open) !== hangar) open = null;
      open ??= ev.id;
      if (hangar) own.add(open);
      first.set(ev.tool_use_id!, open);
      size.set(open, (size.get(open) ?? 0) + 1);
    } else if (ev.kind === 'tool_use' || (visible(ev) && !inQueuePanel(ev, input))) open = null;
  }
  const running = new Set([...input.running].flatMap((id) => first.get(id) ?? []));
  const groupOf = (ev: ChatEvent) => first.get(ev.tool_use_id ?? '');
  return {
    /** O lote de dois ou mais em que a chamada entra; o de sessão própria vale também sozinho. */
    batchOf: (ev: ChatEvent) => { const group = groupOf(ev); return group && (size.get(group)! > 1 || own.has(group)) ? group : undefined; },
    callOf,
    /** O lote inteiro espera quem ainda roda, para o grupo não aparecer em dois lugares. */
    isHeld: (ev: ChatEvent) => {
      if (ev.kind !== 'tool_use') return false;
      const group = groupOf(ev);
      return group ? running.has(group) : input.running.has(ev.tool_use_id ?? '');
    },
  };
}
/** Põe a chamada na linha do lote dela, que é a última ou nasce agora. */
function pushToBatch(rows: MessageRow[], batch: string, ev: ChatEvent, call?: SubagentCall) {
  const last = rows[rows.length - 1];
  if (last?.type !== 'agents' || last.id !== `a-${batch}`) rows.push({ type: 'agents', id: `a-${batch}`, parts: [ev], ...(call && { calls: [call] }) });
  else if (!last.parts.some((part) => part.tool_use_id === ev.tool_use_id)) {
    last.parts.push(ev);
    if (call) last.calls?.push(call);
  }
}
const sameCalls = (a: SubagentCall[] = [], b: SubagentCall[] = []) => a.length === b.length
  && a.every((call, i) => call.eventId === b[i].eventId && call.name === b[i].name && call.opened === b[i].opened && call.later === b[i].later);
const emptyGroup = (): GroupState => ({ mode: null, count: 0, first: '' });

function configKey(input: ProjectionInput): string {
  return JSON.stringify([input.pref, input.merge, !!input.everyRun, !!input.hideTools, input.tasksEnabled, input.pagesEnabled,
    [...input.running].sort(), input.queuePanel?.entries.map((e) => e.id).sort() ?? []]);
}

function sameRow(a: MessageRow, b: MessageRow, results: Map<string, ChatEvent>, before: Map<string, ChatEvent>): boolean {
  if (a.type !== b.type || a.dayTs !== b.dayTs) return false;
  if (a.type === 'event') return b.type === 'event' && a.ev === b.ev;
  if (a.type === 'tasks') return b.type === 'tasks' && a.tasks === b.tasks;
  if (a.type === 'page' || a.type === 'computer') return (b.type === 'page' || b.type === 'computer') && a.ev === b.ev
    && results.get(a.ev.tool_use_id ?? '') === before.get(a.ev.tool_use_id ?? '');
  if (a.type === 'agents') return b.type === 'agents' && a.parts.length === b.parts.length && a.parts.every((ev, i) => ev === b.parts[i]) && sameCalls(a.calls, b.calls);
  return b.type === 'fold' && a.parts.length === b.parts.length
    && a.parts.every((ev, i) => ev === b.parts[i]
      && results.get(ev.tool_use_id ?? '') === before.get(ev.tool_use_id ?? ''));
}

/** A revisão igual autoriza apenas a cauda; sem ela, um array novo é uma substituição. */
export function projectConversation(before: ConversationProjection | null, input: ProjectionInput): ConversationProjection {
  const everyRun = !!input.everyRun;
  const groupMin = everyRun ? 1 : 3;
  const config = configKey(input);
  if (before && before.events === input.events && before.revision === input.eventsRevision && before.config === config) return before;
  const append = !!before && before.config === config && input.eventsRevision !== undefined
    && before.revision === input.eventsRevision && input.events.length >= before.events.length
    // Subagente novo pode entrar no lote de um que já virou linha; a volta da chamada diz o nome com que ele abriu.
    && !input.events.slice(before.events.length).some((ev) => isAgentCall(ev) || opensSubagent(ev, input)
      || (ev.kind === 'tool_result' && !!before.tools.get(ev.tool_use_id ?? '')?.some((call) => opensSubagent(call, input))));
  if (append && before.events.length === input.events.length) return { ...before, events: input.events };
  const start = append ? before.events.length : 0;
  // Só os recipientes são copiados: eventos e linhas já publicados nunca são alterados.
  const next: ConversationProjection = append ? {
    ...before, events: input.events, rows: before.rows.slice(), group: { ...before.group },
    results: new Map(before.results), tools: new Map(before.tools), toolRows: new Map(before.toolRows),
    eventRows: new Map(before.eventRows), taskEvents: before.taskEvents.slice(), seenIds: new Set(before.seenIds),
  } : {
    events: input.events, revision: input.eventsRevision, config, rows: [], data: [], results: new Map(),
    tools: new Map(), toolRows: new Map(), eventRows: new Map(), group: emptyGroup(),
    lastDay: '', lastSent: null, taskEvents: [], tasks: [], taskAnchor: null, lastAnchor: null, seenIds: new Set(), duplicateIds: false, held: [],
  };
  const batches = append ? null : agentBatches(input);
  const { rows } = next;
  const changedResults = new Set<string>();
  let tasksChanged = !append;
  let normalizeKeys = append && before.duplicateIds && before.group.mode !== null;
  // Resultados são lidos antes da montagem: um lote pode trazer o resultado antes da chamada.
  for (let i = start; i < input.events.length; i++) {
    const ev = input.events[i];
    if (ev.kind === 'tool_result' && ev.tool_use_id) {
      if (next.results.get(ev.tool_use_id) !== ev) changedResults.add(ev.tool_use_id);
      next.results.set(ev.tool_use_id, ev);
    }
  }
  const pageOf = (ev: ChatEvent) => {
    const result = next.results.get(ev.tool_use_id ?? '');
    return input.pagesEnabled && result && !result.is_error ? htmlPageFromResult(ev.tool_name, result.result) : null;
  };
  const remember = (ev: ChatEvent, index: number) => {
    next.eventRows.set(ev.id, index);
    if (ev.kind === 'tool_use' && ev.tool_use_id) next.toolRows.set(ev, index);
  };
  // Só o trecho da cauda exclusivo desta chamada pode crescer sem copiar seus recipientes.
  let editableFold: MessageRow | undefined;
  const addFold = (ev: ChatEvent, id: string, extend: boolean) => {
    const index = rows.length - 1;
    let last = rows[index];
    if (last?.type === 'fold' && (input.merge || extend)) {
      if (last !== editableFold) {
        last = { ...last, parts: last.parts.slice(), summary: appendFoldSummary(last.summary, [], resultOf(next.results)), resultOf: resultOf(next.results) };
        rows[index] = last;
      }
      last.parts.push(ev);
      accumulateFoldSummary(last.summary!, [ev], resultOf(next.results));
      editableFold = last;
      remember(ev, index);
      return index;
    }
    editableFold = { type: 'fold', id: `f-${id}`, parts: [ev], summary: appendFoldSummary(undefined, [ev], resultOf(next.results)), resultOf: resultOf(next.results) };
    rows.push(editableFold);
    remember(ev, rows.length - 1);
    return rows.length - 1;
  };
  for (let i = start; i < input.events.length; i++) {
    const ev = input.events[i];
    const kind = ev.kind;
    let dayTs: number | undefined;
    if (ev.ts != null) {
      const day = new Date(ev.ts * 1000).toDateString();
      if (day !== next.lastDay) { dayTs = ev.ts; next.lastDay = day; }
    }
    if (reachedAgent(ev) && ev.ts) next.lastSent = ev.ts * 1000;
    if (kind === 'tool_result') continue;
    if (next.seenIds.has(ev.id) || (next.duplicateIds && /#\d+$/.test(ev.id))) {
      normalizeKeys = true;
      next.duplicateIds = true;
    }
    next.seenIds.add(ev.id);
    if (kind === 'tool_use' && ev.tool_use_id) {
      const id = ev.tool_use_id;
      next.tools.set(id, [...(next.tools.get(id) ?? []), ev]);
    }
    if (isTask(ev)) {
      next.taskEvents.push(ev);
      next.taskAnchor = next.lastAnchor;
      tasksChanged = true;
    } else next.lastAnchor = ev.id;
    if (batches?.isHeld(ev)) {
      if (!next.held.some((held) => held.tool_use_id === ev.tool_use_id)) next.held.push(ev);
      continue;
    }
    if (!visible(ev) || (input.tasksEnabled && isTask(ev))
      || (kind === 'tool_use' && input.running.has(ev.tool_use_id ?? ''))
      || inQueuePanel(ev, input)) continue;
    const batch = batches?.batchOf(ev);
    const g = next.group;
    if (kind === 'work') {
      next.group = emptyGroup();
      addFold(ev, `w-${ev.id}`, false);
    } else if ((kind === 'thinking' && !isProgressUpdate(ev)) || (g.mode === 'thought' && kind === 'tool_use' && !batch
      && !isHtmlRenderTool(ev.tool_name) && !isComputerRun(ev) && entraNoPensamento(input.pref, ev.tool_name))) {
      const extend = g.mode === 'thought';
      addFold(ev, extend ? `p-${g.first}` : `p-${ev.id}`, extend);
      if (!extend) g.first = ev.id;
      g.mode = 'thought';
      g.count = 0;
    } else if (batch) {
      next.group = emptyGroup();
      pushToBatch(rows, batch, ev, batches?.callOf(ev));
      remember(ev, rows.length - 1);
    } else if (kind === 'tool_use' && isComputerRun(ev)) {
      next.group = emptyGroup();
      rows.push({ type: 'computer', id: `c-${ev.id}`, ev, resultOf: resultOf(next.results) });
      remember(ev, rows.length - 1);
    } else if (kind === 'tool_use' && ev.tool_name !== 'Agent' && !isHtmlRenderTool(ev.tool_name)) {
      const extend = g.mode === 'run';
      if (!extend) { g.first = ev.id; g.count = 0; }
      g.count++;
      if (!input.merge && extend && g.count === 3 && !everyRun) {
        const first = rows[rows.length - 2], second = rows[rows.length - 1];
        if (first.type === 'fold' && second.type === 'fold') {
          const left = first.summary!, right = second.summary!;
          const summary: FoldSummary = {
            lines: [...left.lines, ...right.lines], counts: left.counts.map((count, i) => count + right.counts[i]),
            calls: left.calls + right.calls, thoughts: left.thoughts + right.thoughts,
            failures: left.failures + right.failures, memories: left.memories + right.memories, live: new Set([...left.live, ...right.live]),
            summarized: left.summarized || right.summarized,
          };
          const row: MessageRow = { type: 'fold', id: `f-g-${g.first}`,
            parts: [...first.parts, ...second.parts, ev],
            summary: accumulateFoldSummary(summary, [ev], resultOf(next.results)), resultOf: resultOf(next.results) };
          rows.splice(rows.length - 2, 2, row);
          editableFold = row;
          for (const part of row.parts) remember(part, rows.length - 1);
        }
      } else {
        const index = addFold(ev, g.count >= groupMin ? `g-${g.first}` : ev.id, extend && g.count > groupMin);
        if (input.merge && !everyRun && g.count === 3 && rows[index].id === `f-${g.first}`) {
          rows[index].id = `f-g-${g.first}`;
        }
      }
      g.mode = 'run';
    } else if (kind === 'tool_use') {
      next.group = emptyGroup();
      const page = pageOf(ev);
      if (page) {
        rows.push({ type: 'page', id: `p-${ev.id}`, ev, page });
        remember(ev, rows.length - 1);
      } else addFold(ev, ev.id, false);
    } else {
      next.group = emptyGroup();
      rows.push({ type: 'event', id: ev.id, ev, ...(ev.orq && { dayTs }) });
      remember(ev, rows.length - 1);
    }
  }
  for (const id of changedResults) {
    const tools = next.tools.get(id) ?? [];
    if (tools.some(isTask)) tasksChanged = true;
    const usesByRow = new Map<number, ChatEvent[]>();
    for (const ev of append ? before.tools.get(id) ?? [] : []) {
      const index = next.toolRows.get(ev);
      if (index !== undefined) usesByRow.set(index, [...(usesByRow.get(index) ?? []), ev]);
    }
    for (const [index, uses] of usesByRow) {
      const row = rows[index];
      if (row.type === 'fold') rows[index] = { ...row, parts: row.parts.slice(),
        summary: row.summary && updateFoldSummary(row.summary, uses, before?.results.get(id) ?? null, next.results.get(id) ?? null),
        resultOf: resultOf(next.results) };
      else if (row.type === 'computer') rows[index] = { ...row, resultOf: resultOf(next.results) };
    }
  }
  // Uma página que acabou de chegar corta apenas o trecho que a continha.
  const pageChanges = [...changedResults].filter((id) => (next.tools.get(id) ?? []).some((ev) => isHtmlRenderTool(ev.tool_name)));
  if (pageChanges.length && append) {
    const affected = new Set(pageChanges.flatMap((id) => (next.tools.get(id) ?? []).map((ev) => next.toolRows.get(ev))).filter((i): i is number => i !== undefined));
    for (const index of [...affected].sort((a, b) => b - a)) {
      const row = rows[index];
      if (row.type !== 'fold' && row.type !== 'page') continue;
      let from = index, to = index + 1;
      if (row.type === 'page' && !pageOf(row.ev) && input.merge) {
        if (rows[from - 1]?.type === 'fold') from--;
        if (rows[to]?.type === 'fold') to++;
      }
      const parts = rows.slice(from, to).flatMap((r) => r.type === 'fold' ? r.parts : r.type === 'page' ? [r.ev] : []);
      const replacement = foldConversation(agruparConversa(parts, { entraNoPensamento: (name) => entraNoPensamento(input.pref, name), groupMin }), input.merge, pageOf)
        .map((r) => ({ ...r, ...(r.type === 'fold' && { summary: appendFoldSummary(undefined, r.parts, resultOf(next.results)) }), resultOf: resultOf(next.results) }));
      // O trecho que herdou a chave de antes da parte antiga não a perde no corte.
      const [head] = replacement;
      if (row.type === 'fold' && head?.type === 'fold' && !replacement.some((r) => r.id === row.id)) replacement[0] = { ...head, id: row.id };
      rows.splice(from, to - from, ...replacement);
    }
    next.toolRows.clear(); next.eventRows.clear();
    rows.forEach((row, i) => {
      if (row.type === 'fold' || row.type === 'agents') row.parts.forEach((ev) => remember(ev, i));
      else if (row.type === 'event' || row.type === 'page' || row.type === 'computer') remember(row.ev, i);
    });
  }
  if (normalizeKeys) {
    const days = new Map(rows.flatMap((r) => r.type === 'event' ? [[r.ev, r.dayTs] as const] : []));
    const visibleEvents = input.events.filter((ev) => ev.kind !== 'tool_result' && visible(ev) && !(input.tasksEnabled && isTask(ev))
      && !(ev.kind === 'tool_use' && (input.running.has(ev.tool_use_id ?? '') || next.held.some((held) => held.tool_use_id === ev.tool_use_id)))
      && !inQueuePanel(ev, input));
    const { batchOf, callOf } = batches ?? agentBatches(input);
    // Um aviso guarda o lugar de cada lote: as chaves se desempatam na conversa inteira, de uma vez.
    const lots: MessageRow[] = [];
    const placed = visibleEvents.flatMap((ev): ChatEvent[] => {
      const batch = batchOf(ev);
      if (!batch) return [ev];
      const known = lots.length;
      pushToBatch(lots, batch, ev, callOf(ev));
      return lots.length > known ? [{ id: `a-${batch}`, kind: 'notice' }] : [];
    });
    const lotOf = new Map(lots.map((row) => [row.id, row]));
    const normalized = foldConversation(agruparConversa(placed, { entraNoPensamento: (name) => entraNoPensamento(input.pref, name), groupMin }), input.merge, pageOf)
      .map((r): MessageRow => (r.type === 'event' && r.ev.kind === 'notice' && lotOf.get(r.ev.id)) || r);
    rows.splice(0, rows.length, ...normalized.map((r) => ({ ...r,
      ...(r.type === 'event' && r.ev.orq && { dayTs: days.get(r.ev) }),
      ...(r.type === 'fold' && { summary: appendFoldSummary(undefined, r.parts, resultOf(next.results)), resultOf: resultOf(next.results) }),
      ...(r.type === 'computer' && { resultOf: resultOf(next.results) }),
    })));
    next.toolRows.clear(); next.eventRows.clear();
    rows.forEach((row, i) => {
      if (row.type === 'fold' || row.type === 'agents') row.parts.forEach((ev) => remember(ev, i));
      else if (row.type === 'event' || row.type === 'page' || row.type === 'computer') remember(row.ev, i);
    });
  }
  if (tasksChanged && input.tasksEnabled) {
    const sameTasks = before && before.config === config && before.taskEvents.length === next.taskEvents.length
      && next.taskEvents.every((ev, i) => ev === before.taskEvents[i] && next.results.get(ev.tool_use_id ?? '') === before.results.get(ev.tool_use_id ?? ''));
    next.tasks = sameTasks ? before.tasks : foldTasks(next.taskEvents, (id) => next.results.get(id));
  }
  if (!append && before) {
    const old = new Map(before.rows.map((row) => [row.id, row]));
    const taken = new Set(rows.map((row) => row.id));
    let foldOf: Map<string, string> | undefined;
    for (let i = 0; i < rows.length; i++) {
      const row = rows[i];
      // A parte antiga emenda no começo do trecho: ele guarda a chave que tinha, e com ela o que a pessoa abriu.
      if (row.type === 'fold' && !old.has(row.id)) {
        foldOf ??= new Map(before.rows.flatMap((r) => (r.type === 'fold' ? r.parts.map((part) => [part.id, r.id] as const) : [])));
        const kept = row.parts.map((part) => foldOf!.get(part.id)).find((id) => id !== undefined && !taken.has(id));
        if (kept) { taken.add(kept); rows[i] = { ...row, id: kept }; }
      }
      const previous = old.get(rows[i].id);
      if (previous && sameRow(rows[i], previous, next.results, before.results)) rows[i] = previous;
    }
    if (before.held.length === next.held.length && before.held.every((held, i) => held === next.held[i])) next.held = before.held;
  }
  next.data = rows;
  if (input.tasksEnabled && next.tasks.length) {
    next.data = rows.slice();
    const index = hasOpenTasks(next.tasks)
      ? activeTasksSlot(rows)
      : (next.taskAnchor === null ? -1 : next.eventRows.get(next.taskAnchor) ?? -1) + 1;
    const previous = before?.data.find((row) => row.type === 'tasks');
    const taskRow: MessageRow = previous?.type === 'tasks' && previous.tasks === next.tasks ? previous : { type: 'tasks', id: 'tasks', tasks: next.tasks };
    next.data.splice(index, 0, taskRow);
  }
  return next;
}


// A mensagem digitada do Claude vem sem hora: o turno começa na primeira fala datada dele; sem nenhuma, não conta.
export function turnStart(rows: readonly ListRow[], i: number): number | null {
  for (let j = i; j < rows.length; j++) {
    const row = rows[j];
    if (row.type !== 'event' || row.ev.kind === 'user_msg' && !reachedAgent(row.ev)) continue;
    if (j > i && row.ev.kind === 'user_msg') return null;
    if (row.ev.ts != null) return row.ev.ts * 1000;
  }
  return null;
}

/**
 * Põe o cartão de antes e depois de cada turno depois da última fala do agente nele; turno sem fala ainda
 * fica no fim da conversa. Par de antes da primeira mensagem carregada fica de fora até o histórico antigo
 * chegar (aparece na aba Revisão). `previous` devolve a mesma linha quando os pares não mudaram.
 */
export function placeVisualRows(rows: MessageRow[], pairs: readonly VisualPair[], previous?: readonly ListRow[]): ListRow[] {
  if (!pairs.length) return rows;
  const starts: number[] = [];
  const opener: string[] = [];
  const lastAgent: number[] = [];
  const lastRow: number[] = [];
  rows.forEach((row, i) => {
    const start = row.type === 'event' && reachedAgent(row.ev) ? turnStart(rows, i) : null;
    if (start !== null && row.type === 'event') {
      starts.push(start);
      opener.push(row.ev.id);
      lastAgent.push(-1);
      lastRow.push(i);
      return;
    }
    const turn = starts.length - 1;
    if (turn < 0) return;
    lastRow[turn] = i;
    if (row.type === 'event' && isAgentSpeech(row.ev)) lastAgent[turn] = i;
  });
  const groups = groupVisualPairsByTurn(pairs, starts);
  const old = new Map((previous ?? []).flatMap((r) => (r.type === 'visual' ? [[r.id, r] as const] : [])));
  const after = new Map<number, VisualRow[]>();
  const tail: VisualRow[] = [];
  for (const group of groups) {
    // Sem mensagem carregada nenhuma, a conversa é só o fim.
    if (group.turn < 0 && starts.length) continue;
    const id = group.turn < 0 ? 'visual-start' : `visual-${opener[group.turn]}`;
    const kept = old.get(id);
    const row: VisualRow = kept && kept.pairs.length === group.pairs.length && kept.pairs.every((p, i) => p === group.pairs[i])
      ? kept : { type: 'visual', id, pairs: group.pairs };
    const last = group.turn < 0 ? -1 : lastAgent[group.turn];
    // Turno antigo sem fala do agente: fecha o trecho dele, antes da mensagem seguinte.
    const at = last >= 0 ? last : group.turn >= 0 && group.turn < starts.length - 1 ? lastRow[group.turn] : -1;
    if (at < 0) tail.push(row);
    else after.set(at, [...(after.get(at) ?? []), row]);
  }
  if (!after.size && !tail.length) return rows;
  const out: ListRow[] = [];
  rows.forEach((row, i) => {
    out.push(row);
    const cards = after.get(i);
    if (cards) out.push(...cards);
  });
  out.push(...tail);
  return out;
}
