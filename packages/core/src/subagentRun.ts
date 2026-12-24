// O que a tela de um subagente mostra: título legível, irmãos em lote e as etapas do trabalho dele.
import { isProgressUpdate } from './agentSpeech';
import { summarizeText, toolPhase, type ToolPhase } from './format';
import type { ChatEvent, SubagentRun } from './types';

const TITLE_MAX = 120;
const SKIPPED_LINE = /^(?:#|base directory for this skill:)/i;
// Pedido que abre dizendo onde trabalhar: o lugar não diz o que ele faz.
const PLACE = /^(?:(?:git )?worktree|reposit[oó]rio|repo(?:sitory)?|diret[oó]rio|working directory|cwd|path)\b(?: (?:em|at|in|is|do|da))?:? *(?=~|\/|[A-Za-z]:\\)/i;
// Duas partes ou mais: `/comando` não é caminho.
const PATH = /^(?:~|[A-Za-z]:)?(?:[\\/][^\s,;\\/]+){2,}[\\/]?[\s,;.:—–-]*/;
const CHORE = /^(?:s[oó] leitura|somente leitura|sem compilar|n[aã]o compil|branch\b|read[- ]?only|no builds?\b)/i;

/** A linha sem crases nem caminho: a que abre com o lugar fica com a primeira parte que diz o que fazer. */
function readable(line: string): string {
  const flat = line.replace(/`/g, '').replace(/\bgit -C \S+/g, 'git').trim();
  if (!PLACE.test(flat) && !PATH.test(flat)) return flat;
  for (const sentence of flat.replace(/([.;])\s+/g, '$1\n').split('\n')) {
    const said = sentence.replace(PLACE, '').replace(PATH, '').split(/,\s+/).filter((part) => part && !CHORE.test(part)).join(', ');
    if (said) return said;
  }
  return '';
}

type Titled = Pick<SubagentRun, 'description' | 'prompt' | 'agentPath' | 'nickname' | 'agentId'>;

/** O que ele faz em uma linha: a descrição do lançamento ou, sem ela, a primeira linha do pedido que diz o que fazer. */
export function subagentRunTitle(run: Titled): string {
  const given = run.description?.trim();
  if (given) return summarizeText(given, TITLE_MAX);
  const lines = (run.prompt ?? '').split('\n').map((line) => line.trim()).filter(Boolean);
  let first = '';
  let said = '';
  for (const line of lines) {
    if (SKIPPED_LINE.test(line)) continue;
    first ||= line;
    said = readable(line);
    if (said) break;
  }
  said ||= first || (lines[0] ?? '').replace(/^#+\s*/, '');
  return said ? summarizeText(said.replace(/\.$/, ''), TITLE_MAX) : run.agentPath?.split('/').filter(Boolean).at(-1) ?? run.nickname ?? run.agentId;
}

/** Os títulos de uma lista. Sem descrição, o mesmo pedido repartido entre vários daria linhas iguais: elas levam o id. */
export function subagentRunTitles(runs: readonly Titled[]): Map<string, string> {
  const titles = new Map(runs.map((run) => [run.agentId, subagentRunTitle(run)]));
  const count = new Map<string, number>();
  for (const title of titles.values()) count.set(title, (count.get(title) ?? 0) + 1);
  for (const { agentId, description } of runs) {
    const title = titles.get(agentId)!;
    if (!description?.trim() && count.get(title)! > 1) titles.set(agentId, `${title} · ${agentId}`);
  }
  return titles;
}

/** `prefix` é único entre os lotes; `title`, já limpo, pode se repetir. */
export interface TitleGroup<T> { prefix: string; title: string; items: { item: T; label: string }[] }

/** Irmãos pedidos juntos repetem o começo do título ("Revisão: reuso", "Revisão: testes"): o começo vira o nome do lote
 *  e cada um fica com o que o distingue. Quem não divide o começo com ninguém sai em `rest`. */
export function groupByTitle<T>(items: readonly T[], titleOf: (item: T) => string): { groups: TitleGroup<T>[]; rest: T[] } {
  const titles = items.map(titleOf);
  const prefixes = titles.map((title) => [...title.matchAll(/(?:[:,]| [—–·-])\s+/g)]
    .map((at) => title.slice(0, at.index! + at[0].length)).filter((prefix) => prefix.length < title.length).reverse());
  const count = new Map<string, number>();
  for (const prefix of prefixes.flat()) count.set(prefix, (count.get(prefix) ?? 0) + 1);
  const byPrefix = new Map<string, TitleGroup<T>>();
  const chosen = prefixes.map((own) => own.find((prefix) => count.get(prefix)! > 1));
  chosen.forEach((prefix, i) => {
    if (!prefix) return;
    // "…, angle: " só rotula o que vem depois: fora do nome do lote.
    const title = prefix.replace(/,\s+\S+:\s+$/, '').replace(/[\s:,—–·-]+$/, '');
    const group = byPrefix.get(prefix) ?? { prefix, title, items: [] };
    group.items.push({ item: items[i]!, label: titles[i]!.slice(prefix.length) });
    byPrefix.set(prefix, group);
  });
  // Um irmão pode ter ficado num começo mais longo que o do outro, deixando-o sozinho.
  const alone = (prefix: string | undefined) => !prefix || byPrefix.get(prefix)!.items.length < 2;
  return { groups: [...byPrefix.values()].filter((group) => group.items.length > 1), rest: items.filter((_, i) => alone(chosen[i])) };
}

/** Uma etapa do trabalho: chamada, raciocínio, fala no meio do caminho, mensagem recebida ou aviso. */
export interface SubagentStep {
  id: string;
  kind: 'tool' | 'thought' | 'speech' | 'message' | 'notice';
  event: ChatEvent;
  result: ChatEvent | null;
  phase: ToolPhase;
}

/** As etapas na ordem e a resposta final, que só existe com ele parado e sai da lista. O pedido fica de fora: a tela o
 *  mostra à parte. */
export function subagentSteps(events: readonly ChatEvent[], { prompt, ended }: {
  prompt: string | null; ended: 'finished' | 'failed' | null;
}): { steps: SubagentStep[]; reply: string } {
  const results = new Map<string, ChatEvent>();
  for (const event of events) if (event.kind === 'tool_result' && event.tool_use_id) results.set(event.tool_use_id, event);
  const said = (event: ChatEvent) => event.text?.trim() ?? '';
  // Nota que a CLI grava no meio da conversa ("a API voltou"): vem como fala, mas não é dele.
  const isNote = (event: ChatEvent) => event.notice_meta != null && event.notice_meta.level !== 'error';
  // Na falha, fala seguida de chamada era anúncio do que viria: quem parou ali não chegou a responder.
  const last = [...events].reverse().find((event) => (ended === 'failed' && event.kind === 'tool_use') || (event.kind === 'assistant_msg' && !!said(event) && !isNote(event)));
  const reply = ended && last?.kind === 'assistant_msg' ? last : undefined;
  const request = events.find((event) => event.kind === 'user_msg');
  const asked = prompt?.trim();
  const steps: SubagentStep[] = [];
  for (const event of events) {
    const step = (kind: SubagentStep['kind'], result: ChatEvent | null = null, phase: ToolPhase = 'done') =>
      steps.push({ id: event.id, kind, event, result, phase });
    if (event === reply) continue;
    if (isNote(event)) { step('notice'); continue; }
    if (event.kind === 'tool_use') {
      const result = (event.tool_use_id && results.get(event.tool_use_id)) || null;
      // Parado com a chamada aberta: ela não roda mais, e na falha foi nela que ele parou.
      step('tool', result, !result && ended ? (ended === 'failed' ? 'error' : 'done') : toolPhase(result));
    } else if (event.kind === 'thinking' && said(event)) step(isProgressUpdate(event) ? 'speech' : 'thought');
    else if (event.kind === 'assistant_msg' && said(event)) step('speech');
    else if (event.kind === 'user_msg') {
      if (event === request && asked && !event.image_count && said(event).endsWith(asked)) continue;
      step('message');
    } else if (event.kind === 'notice') step('notice');
  }
  return { steps, reply: reply ? said(reply) : '' };
}

/** "42s", "1m 42s", "1h 05m": quanto levou, com a parte que ainda muda à vista. */
export function formatDuration(seconds: number): string {
  const whole = Math.max(0, Math.floor(seconds));
  const two = (n: number) => String(n).padStart(2, '0');
  if (whole < 60) return `${whole}s`;
  return whole < 3600 ? `${Math.floor(whole / 60)}m ${two(whole % 60)}s` : `${Math.floor(whole / 3600)}h ${two(Math.floor((whole % 3600) / 60))}m`;
}
