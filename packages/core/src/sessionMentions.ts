// Lógica pura de menção `@` a sessões vivas (Assistente e sessões normais): detecção sob o cursor,
// filtro/ordenação multi-máquina com detecção de nomes repetidos, inserção/reconciliação de chips e
// fatiamento da bolha enviada para renderizar chips inline clicáveis.
import type { AssistantSessionMention } from './assistant';
import type { Provider, State } from './types';

export interface SessionMentionCandidate {
  /** Alvo canônico relativo à máquina hospedeira: `nome` (local) ou `server_id::nome` (remota). */
  target: string;
  name: string;
  /** Identificador da máquina (`server_id`); `null` quando é a máquina hospedeira/dona. */
  machine: string | null;
  machineLabel: string;
  /** O agente da marca (`agentGlyph`); ausente, a linha mostra a marca do Hangar. */
  agent?: Provider;
  /** `server.id` do app, para abrir a sessão e resolver identidade. */
  serverId: string;
  state: State;
  description: string;
  lastActivity: number;
}

export interface RankedSessionMention extends SessionMentionCandidate {
  /** Duas ou mais sessões vivas compartilham o mesmo `name` em máquinas diferentes. */
  ambiguous: boolean;
}

export interface MentionQueryMatch {
  start: number;
  end: number;
  query: string;
}

export type MentionBubbleSegment =
  | { kind: 'text'; text: string }
  | { kind: 'mention'; mention: AssistantSessionMention };

const BOUNDARY_BEFORE = /[\s([,]/;
const SESSION_NAME_CHAR = /[A-Za-z0-9._-]/;

/** Teto do rótulo de máquina aceito pelo servidor (`MENTION_LABEL_MAX`). */
export const MENTION_LABEL_MAX = 128;

/** Recorta o rótulo da máquina ao limite do servidor sem gerar menção inválida. */
export function clampMentionLabel(label: string | null | undefined): string | null {
  const trimmed = label?.trim() ?? '';
  if (!trimmed) return null;
  const chars = [...trimmed];
  return chars.length <= MENTION_LABEL_MAX ? trimmed : chars.slice(0, MENTION_LABEL_MAX).join('');
}

function isAfterMentionBoundary(text: string, index: number): boolean {
  if (index >= text.length) return true;
  const ch = text[index];
  if (/[\s)\],!?;:]/.test(ch)) return true;
  if (ch === '.') {
    const next = text[index + 1];
    return next === undefined || !SESSION_NAME_CHAR.test(next);
  }
  return false;
}

/** Remove acentos e normaliza para minúsculas para busca tolerante. */
function foldText(value: string): string {
  return value.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();
}

/** Onde `query` casa em `text`, para o destaque da lista; `null` quando casou por outro campo. */
export function matchRange(text: string, query: string): [start: number, end: number] | null {
  const needle = foldText(query.trim());
  const hay = foldText(text);
  // Acento decomposto muda o comprimento ao normalizar, e as posições deixam de valer.
  const start = needle && hay.length === text.length ? hay.indexOf(needle) : -1;
  return start < 0 ? null : [start, start + needle.length];
}

/**
 * Extrai `@consulta` imediatamente antes do cursor (`cursor` em unidades UTF-16).
 * E-mails (`eu@empresa.com`) e `@` precedido de caractere de palavra não abrem o popup;
 * pontuação dentro de caminhos (`@src/foo(bar`) não corta a consulta.
 */
export function mentionQueryAt(text: string, cursor: number): MentionQueryMatch | null {
  if (cursor <= 0 || cursor > text.length) return null;
  let tokenStart = cursor;
  while (tokenStart > 0 && !/\s/.test(text[tokenStart - 1])) tokenStart--;
  const slice = text.slice(tokenStart, cursor);
  const atRel = slice.lastIndexOf('@');
  if (atRel < 0) return null;
  if (atRel > 0 && !BOUNDARY_BEFORE.test(slice[atRel - 1])) return null;
  const start = tokenStart + atRel;
  const query = text.slice(start + 1, cursor);
  if (query.includes('@')) return null;
  return { start, end: cursor, query };
}

/** Conta quantas sessões vivas compartilham cada nome (case-insensitive). */
export function repeatedSessionNames(candidates: readonly SessionMentionCandidate[]): Set<string> {
  const counts = new Map<string, number>();
  for (const c of candidates) {
    const key = c.name.toLowerCase();
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  const repeated = new Set<string>();
  for (const [key, n] of counts) {
    if (n > 1) repeated.add(key);
  }
  return repeated;
}

/**
 * Filtra e ordena sessões vivas para o popup `@`:
 * 1. prefixo do nome; 2. substring no nome; 3. match em `target`, máquina ou descrição.
 * Desempate por `lastActivity` decrescente.
 */
export function filterSessionMentions(
  candidates: readonly SessionMentionCandidate[],
  query: string,
  limit = 12,
): RankedSessionMention[] {
  const repeated = repeatedSessionNames(candidates);
  const needle = foldText(query.trim());
  const scored: { rank: number; item: RankedSessionMention }[] = [];
  for (const c of candidates) {
    const ambiguous = repeated.has(c.name.toLowerCase());
    if (!needle) {
      scored.push({ rank: 0, item: { ...c, ambiguous } });
      continue;
    }
    const name = foldText(c.name);
    const target = foldText(c.target);
    const machine = foldText(c.machineLabel);
    const machineId = foldText(c.machine ?? '');
    const qualified = machineId ? `${machineId}::${name}` : '';
    const desc = foldText(c.description);
    let rank = -1;
    if (name.startsWith(needle)) rank = 0;
    else if (name.includes(needle)) rank = 1;
    else if (target.includes(needle) || qualified.includes(needle) || machine.includes(needle) || machineId.includes(needle)) rank = 2;
    else if (desc.includes(needle)) rank = 3;
    if (rank >= 0) scored.push({ rank, item: { ...c, ambiguous } });
  }
  scored.sort((a, b) => (a.rank - b.rank) || (b.item.lastActivity - a.item.lastActivity) || a.item.name.localeCompare(b.item.name));
  return scored.slice(0, limit).map((s) => s.item);
}

/**
 * Token inserido no texto do campo: reutiliza o token já registrado para o mesmo `target`;
 * senão `@nome` quando único, ou `@nome (Máquina)` quando há nome repetido entre máquinas
 * (sem expor `servidor::nome` cru), caindo para `@target` só se o rótulo colidir.
 */
export function mentionTokenFor(
  candidate: Pick<SessionMentionCandidate, 'name' | 'target' | 'machine' | 'machineLabel'>,
  existing: readonly AssistantSessionMention[],
  ambiguous: boolean,
): string {
  const sameTarget = existing.find((m) => m.target === candidate.target && m.token.startsWith('@'));
  if (sameTarget) return sameTarget.token;
  const short = `@${candidate.name}`;
  const collides = (tok: string) => existing.some((m) => m.token === tok && m.target !== candidate.target);
  if (!ambiguous && !collides(short)) return short;
  const label = clampMentionLabel(candidate.machineLabel);
  if (label) {
    const friendly = `@${candidate.name} (${label})`;
    if (!collides(friendly)) return friendly;
  }
  if (candidate.target.includes('::')) return `@${candidate.target}`;
  if (candidate.machine) return `@${candidate.machine}::${candidate.name}`;
  return short;
}

/** Substitui `@consulta` pelo token escolhido + espaço e atualiza a lista deduplicada de menções. */
export function insertSessionMention(
  text: string,
  range: { start: number; end: number },
  candidate: RankedSessionMention,
  existing: readonly AssistantSessionMention[],
  maxMentions = 10,
): { text: string; cursor: number; mention: AssistantSessionMention | null; mentions: AssistantSessionMention[]; limited?: boolean } {
  const already = existing.findIndex((m) => m.target === candidate.target);
  if (already < 0 && existing.length >= maxMentions) {
    return { text, cursor: range.end, mention: null, mentions: [...existing], limited: true };
  }
  const token = mentionTokenFor(candidate, existing, candidate.ambiguous);
  const after = text.slice(range.end);
  const insert = after.startsWith(' ') ? token : `${token} `;
  const nextText = `${text.slice(0, range.start)}${insert}${after}`;
  const cursor = range.start + insert.length + (after.startsWith(' ') ? 1 : 0);
  const mention: AssistantSessionMention = {
    token,
    target: candidate.target,
    name: candidate.name,
    machine: candidate.machine,
    machine_label: clampMentionLabel(candidate.machineLabel),
  };
  const nextMentions = already >= 0
    ? existing.map((m, i) => (i === already ? mention : m))
    : [...existing, mention];
  return { text: nextText, cursor, mention, mentions: nextMentions };
}

/** Mantém na bandeja só as menções cujo `token` completo continua reconhecido no texto. */
export function reconcileSessionMentions(
  text: string,
  mentions: readonly AssistantSessionMention[],
): AssistantSessionMention[] {
  if (!mentions.length) return [];
  const present = new Set<string>();
  for (const seg of splitMentionSegments(text, mentions)) {
    if (seg.kind === 'mention') present.add(seg.mention.target);
  }
  const kept = mentions.filter((m) => present.has(m.target));
  return kept.length === mentions.length ? [...mentions] : kept;
}

/** Remove uma menção pela chave `target` preservando tokens mais longos (ex.: `@api` não toca `@api.v2`). */
export function removeSessionMention(
  text: string,
  mentions: readonly AssistantSessionMention[],
  target: string,
): { text: string; mentions: AssistantSessionMention[] } {
  const removed = mentions.find((m) => m.target === target);
  if (!removed) return { text, mentions: [...mentions] };
  const segments = splitMentionSegments(text, mentions);
  let out = '';
  for (const seg of segments) {
    if (seg.kind === 'mention') {
      if (seg.mention.target === target) continue;
      out += seg.mention.token;
    } else {
      let chunk = seg.text;
      if (out.endsWith(' ') && chunk.startsWith(' ')) chunk = chunk.slice(1);
      out += chunk;
    }
  }
  const nextText = out.replace(/[ \t]{2,}/g, ' ').replace(/^[ \t]+/, '');
  return { text: nextText, mentions: mentions.filter((m) => m.target !== target) };
}

/** Fallback para servidor antigo (`api_level < ASSISTANT_MENTIONS_API`): expande tokens em uma única passagem. */
export function expandMentionsForLegacyServer(
  text: string,
  mentions: readonly AssistantSessionMention[],
): string {
  if (!text || !mentions.length) return text;
  return splitMentionSegments(text, mentions)
    .map((seg) => (seg.kind === 'mention' ? `@${seg.mention.target}` : seg.text))
    .join('');
}

/**
 * Divide o texto de uma mensagem enviada em pedaços de texto e chips de menção inline,
 * priorizando tokens mais longos (para `@delphi-02::api` não ser partido por `@delphi-02`).
 */
export function splitMentionSegments(
  text: string,
  mentions: readonly AssistantSessionMention[],
): MentionBubbleSegment[] {
  if (!text || !mentions.length) return text ? [{ kind: 'text', text }] : [];
  const ordered = [...mentions]
    .filter((m) => m.token.startsWith('@') && m.token.length > 1)
    .sort((a, b) => b.token.length - a.token.length);
  if (!ordered.length) return [{ kind: 'text', text }];
  const out: MentionBubbleSegment[] = [];
  let i = 0;
  let plainStart = 0;
  while (i < text.length) {
    const boundaryOk = i === 0 || BOUNDARY_BEFORE.test(text[i - 1]);
    let matched: AssistantSessionMention | null = null;
    if (boundaryOk && text[i] === '@') {
      for (const m of ordered) {
        if (!text.startsWith(m.token, i)) continue;
        if (isAfterMentionBoundary(text, i + m.token.length)) {
          matched = m;
          break;
        }
      }
    }
    if (matched) {
      if (i > plainStart) out.push({ kind: 'text', text: text.slice(plainStart, i) });
      out.push({ kind: 'mention', mention: matched });
      i += matched.token.length;
      plainStart = i;
    } else {
      i++;
    }
  }
  if (plainStart < text.length) out.push({ kind: 'text', text: text.slice(plainStart) });
  return out;
}
