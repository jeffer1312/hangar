import { familiaTool, isComputerRun, isMemorySaved, toolPhase, type FamiliaTool, type ChatEvent, type HtmlPageRef, type ItemConversa, type Task } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

// Linha da lista do chat no layout do nativo: mensagem, ou um trecho de trabalho (raciocínios e
// chamadas seguidas) dobrado numa linha só.
export type ConversationRow =
  | { type: 'event'; id: string; ev: ChatEvent }
  | { type: 'fold'; id: string; parts: ChatEvent[] }
  | { type: 'tasks'; id: string; tasks: Task[] }
  /** Página publicada pelo html_render: fora de qualquer trecho, ela existe para ser vista. */
  | { type: 'page'; id: string; ev: ChatEvent; page: HtmlPageRef }
  /** Chamada do Computer Use: fora de qualquer trecho, em toda pele, porque mostra as etapas ao vivo. */
  | { type: 'computer'; id: string; ev: ChatEvent };

// Na Árvore (`merge`), junta o que o agruparConversa separou (pensamento, chamada solta, grupo)
// quando vem em sequência: entre duas mensagens o nativo mostra UM resumo, não um bloco por tipo.
// No Clássico e nos Chips cada item do core vira o seu trecho. A regra de quem entra no pensamento
// continua no core; aqui só muda o desenho. O id do trecho é o do primeiro item, então fica estável
// enquanto o trecho cresce na cauda durante o streaming. `pageOf` diz se a chamada já publicou uma
// página; rodando ainda ou com erro, ela segue como linha comum do trecho.
export function foldConversation(
  items: ItemConversa[],
  merge = true,
  pageOf: (ev: ChatEvent) => HtmlPageRef | null = () => null,
): ConversationRow[] {
  const rows: ConversationRow[] = [];
  let open: { type: 'fold'; id: string; parts: ChatEvent[] } | null = null;
  for (const item of items) {
    if (item.type === 'event') {
      open = null;
      rows.push(item);
      continue;
    }
    if (item.type === 'tool') {
      if (isComputerRun(item.ev)) {
        open = null;
        rows.push({ type: 'computer', id: `c-${item.id}`, ev: item.ev });
        continue;
      }
      const page = pageOf(item.ev);
      if (page) {
        open = null;
        rows.push({ type: 'page', id: `p-${item.id}`, ev: item.ev, page });
        continue;
      }
    }
    const parts = item.type === 'tool' ? [item.ev] : item.type === 'group' ? item.tools : item.eventos;
    if (!merge) rows.push({ type: 'fold', id: `f-${item.id}`, parts });
    else if (open) { for (const part of parts) open.parts.push(part); }
    else {
      open = { type: 'fold', id: `f-${item.id}`, parts: parts.slice() };
      rows.push(open);
    }
  }
  return rows;
}

export interface FoldSummary {
  lines: ChatEvent[];
  calls: number;
  thoughts: number;
  counts: number[];
  failures: number;
  /** `memory_save` que virou nota: vira "· 1 memória guardada" no título. */
  memories: number;
  live: Set<ChatEvent>;
  /** Tem trecho que veio resumido do servidor. */
  summarized: boolean;
}

/** A ordem das contagens do resumo. */
const FAMILIES: FamiliaTool[] = ['leu', 'buscou', 'editou', 'criou', 'rodou', 'outra'];
const family = (name: string | null | undefined) => FAMILIES.indexOf(familiaTool(name));

export function appendFoldSummary(before: FoldSummary | undefined, parts: ChatEvent[], resultOf: (ev: ChatEvent) => ChatEvent | null): FoldSummary {
  const out: FoldSummary = before ? { ...before, lines: before.lines.slice(), counts: before.counts.slice(), live: new Set(before.live) }
    : { lines: [], calls: 0, thoughts: 0, counts: [0, 0, 0, 0, 0, 0], failures: 0, memories: 0, live: new Set(), summarized: false };
  return accumulateFoldSummary(out, parts, resultOf);
}

/** Acumula apenas em um resumo ainda não publicado, exclusivo do chamador. */
export function accumulateFoldSummary(out: FoldSummary, parts: ChatEvent[], resultOf: (ev: ChatEvent) => ChatEvent | null): FoldSummary {
  for (const ev of parts) {
    if (ev.kind === 'thinking') { out.thoughts++; out.lines.push(ev); }
    else if (ev.kind === 'work' && ev.work) {
      const { thoughts, read, searched, edited, created, ran, other, failures, memories } = ev.work;
      out.lines.push(ev);
      out.summarized = true;
      out.thoughts += thoughts; out.failures += failures; out.memories += memories;
      [read, searched, edited, created, ran, other].forEach((n, i) => { out.counts[i] += n; out.calls += n; });
    }
    else if (ev.kind === 'tool_use' && ev.tool_name !== 'ToolSearch') {
      out.lines.push(ev); out.calls++; out.counts[family(ev.tool_name)]++;
      const result = resultOf(ev);
      const phase = toolPhase(result);
      if (phase === 'pending') out.live.add(ev);
      if (phase === 'error') out.failures++;
      if (isMemorySaved(ev, result)) out.memories++;
    }
  }
  return out;
}

export function updateFoldSummary(before: FoldSummary, uses: ChatEvent[], oldResult: ChatEvent | null, result: ChatEvent | null): FoldSummary {
  const oldPhase = toolPhase(oldResult), phase = toolPhase(result);
  const counted = uses.filter((ev) => ev.tool_name !== 'ToolSearch');
  const memories = counted.reduce((n, ev) => n + Number(isMemorySaved(ev, result)) - Number(isMemorySaved(ev, oldResult)), 0);
  if (oldPhase === phase && !memories) return before;
  const out = { ...before, live: new Set(before.live), memories: before.memories + memories };
  for (const ev of counted) {
    if (phase === 'pending') out.live.add(ev); else out.live.delete(ev);
    out.failures += Number(phase === 'error') - Number(oldPhase === 'error');
  }
  return out;
}

export const callsLabel = (n: number) => (n === 1 ? m.native_chip_calls_1() : m.native_chip_calls({ n }));

/** Contagem por família na ordem do resumo: "12 arquivos", "5 edições", "34 comandos". */
function countLabels([read, searched, edited, created, ran, other]: number[]): string[] {
  const edits = edited + created;
  return [
    read ? (read === 1 ? m.native_capsule_files_1() : m.native_capsule_files({ n: read })) : '',
    searched ? (searched === 1 ? m.native_capsule_searches_1() : m.native_capsule_searches({ n: searched })) : '',
    edits ? (edits === 1 ? m.native_capsule_edits_1() : m.native_capsule_edits({ n: edits })) : '',
    ran ? (ran === 1 ? m.native_capsule_commands_1() : m.native_capsule_commands({ n: ran })) : '',
    other ? (other === 1 ? m.native_capsule_actions_1() : m.native_capsule_actions({ n: other })) : '',
  ].filter(Boolean);
}

/** "Pensou 5× · 12 arquivos · 5 edições": as mesmas palavras da linha ao vivo, que vira este resumo ao terminar. */
export function summaryTitle(summary: FoldSummary): string {
  const n = summary.thoughts;
  const thought = !n ? [] : [n === 1 ? m.native_capsule_thought_times_1() : m.native_capsule_thought_times({ n })];
  return [...thought, ...countLabels(summary.counts)].join(' · ');
}

/** O que o trecho já fez, para a linha ao vivo: "1 arquivo", "2 edições", "1 falhou". O pensamento e a
 *  chamada em curso ficam de fora, como no app de PC: a linha já diz os dois. */
export function doneSoFar(summary: FoldSummary): string[] {
  const counts = summary.counts.slice();
  for (const ev of summary.live) counts[family(ev.tool_name)]--;
  return [...countLabels(counts), memoriesLabel(summary.memories), failedLabel(summary.failures)].filter(Boolean);
}

/** "1 memória guardada" / "N memórias guardadas"; vazio sem nenhuma. */
export function memoriesLabel(n: number): string {
  return n === 0 ? '' : n === 1 ? m.mobile_tool_sheet_memory_saved_1() : m.mobile_tool_sheet_memory_saved({ n });
}

/** "1 falhou" / "N falharam"; vazio sem falha. */
export function failedLabel(n: number): string {
  return n === 0 ? '' : n === 1 ? m.native_tools_failed_1() : m.native_tools_failed({ n });
}

const FILE_TOOLS = new Set(['Read', 'NotebookRead', 'Write', 'Edit', 'MultiEdit', 'NotebookEdit']);

/** Alvo da linha: nas ferramentas de arquivo só o nome do arquivo, que é o que cabe no celular. */
export function callTarget(name: string | null | undefined, summary: string): string {
  return name && FILE_TOOLS.has(name) ? summary.replace(/^.*\//, '') : summary;
}
