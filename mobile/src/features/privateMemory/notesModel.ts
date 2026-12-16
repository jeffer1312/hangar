import { memoryDayText, providerName, type MemoryListSort, type MemoryNote, type MemoryPlaceId, type TeamDraft } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { tildePath, type TagToneName } from './memoryPageModel';

/** O lugar vindo da rota; texto fora do formato não abre nada. */
export function placeParam(raw: string | undefined): MemoryPlaceId | null {
  if (raw === 'pessoal' || raw === 'conhecimento') return raw;
  return raw && /^projeto:.+/.test(raw) ? (raw as MemoryPlaceId) : null;
}

/** Filtro de tipo da lista; `all` = todas. A caixa de entrada não tem ficha própria, como no mock. */
export type KindFilter = 'all' | 'decision' | 'solution' | 'note' | 'summary';
export const KIND_FILTERS: readonly KindFilter[] = ['all', 'decision', 'solution', 'note', 'summary'];
export const SORTS: readonly MemoryListSort[] = ['recent', 'used', 'never'];

export function kindFilterLabel(kind: KindFilter): string {
  switch (kind) {
    case 'all': return m.mobile_memory_kinds_all();
    case 'decision': return m.mobile_memory_kinds_decision();
    case 'solution': return m.mobile_memory_kinds_solution();
    case 'note': return m.mobile_memory_kinds_note();
    case 'summary': return m.mobile_memory_kinds_summary();
  }
}

export function sortLabel(sort: MemoryListSort): string {
  return sort === 'used' ? m.mobile_memory_sort_used() : sort === 'never' ? m.mobile_memory_sort_never() : m.mobile_memory_sort_recent();
}

/** Nome e tom da etiqueta de tipo: decisão no destaque, solução em verde, resumo em âmbar, o resto neutro. */
export function kindTag(kind: MemoryNote['kind']): { text: string; tone: TagToneName } {
  switch (kind) {
    case 'decision': return { text: m.memory_beta_decision(), tone: 'accent' };
    case 'solution': return { text: m.memory_beta_solution(), tone: 'ok' };
    case 'summary': return { text: m.memory_beta_summary_kind(), tone: 'warn' };
    case 'inbox': return { text: m.memory_beta_inbox(), tone: 'plain' };
    default: return { text: m.memory_beta_note(), tone: 'plain' };
  }
}

/** "Lida 14×" ou "nunca usada", na linha da lista. */
export const usesShort = (reads: number) => (reads > 0 ? m.mobile_memory_reads_short({ n: reads }) : m.mobile_memory_never_used());

/** Quando a nota mudou pela última vez, como "hoje" ou "ontem". `updated_at` em ISO. */
export function noteWhen(updatedAt: string, now = new Date()): string {
  const at = Date.parse(updatedAt);
  return Number.isNaN(at) ? '' : memoryDayText(at / 1000, now);
}

/** "Mostrar mais · 5 de 318"; com o teto da busca, "5 de pelo menos 100". */
export function moreText(shown: number, total: number, capped = false): string {
  return m.mobile_memory_more({ shown, total: capped ? m.memory_page_at_least({ n: total }) : total });
}

/** Frase do que vale, embaixo do título da lista. */
export function placeLead(place: MemoryPlaceId, dir?: string): string {
  if (place === 'pessoal') return m.mobile_memory_lead_personal();
  if (place === 'conhecimento') return m.mobile_memory_lead_knowledge();
  return dir ? m.mobile_memory_lead_project({ dir: tildePath(dir) }) : m.mobile_memory_lead_project_plain();
}

/** "Vale para" da nota aberta. */
export function validFor(place: MemoryPlaceId, name: string): string {
  if (place === 'pessoal') return m.mobile_memory_valid_personal();
  if (place === 'conhecimento') return m.mobile_memory_valid_knowledge();
  return m.mobile_memory_valid_project({ name });
}

// providerName põe "Claude" em provider desconhecido; aqui o nome cru é mais honesto.
function agentName(provider: string) {
  const name = providerName(provider as Parameters<typeof providerName>[0]);
  return name === providerName('claude') && provider !== 'claude' ? provider : name;
}

/**
 * "De onde veio": o resumo de uma conversa grava `{provider, conversation}` em JSON, a importação grava "Importação <lote>";
 * o resto é texto livre e aparece como está.
 */
export function evidenceText(evidence: string | null | undefined): string {
  const raw = evidence?.trim();
  if (!raw) return m.mobile_memory_from_owner();
  if (raw.startsWith('{')) {
    try {
      const parsed = JSON.parse(raw) as { provider?: unknown; conversation?: unknown };
      if (typeof parsed.provider === 'string' && typeof parsed.conversation === 'string') {
        return m.mobile_memory_from_conversation({ agent: agentName(parsed.provider), conversation: parsed.conversation });
      }
    } catch { /* texto livre que começa com chave */ }
  }
  const batch = /^Importação (.+)$/.exec(raw);
  return batch ? m.mobile_memory_from_import({ batch: batch[1] }) : raw;
}

/** O arquivo relativo à pasta do lugar quando dá (`decisions/x.md`); fora dela, com `~`. */
export function relativeFile(file: string, dir?: string): string {
  if (dir) {
    const base = dir.replace(/[\\/]+$/, '');
    if (file.startsWith(base + '/') || file.startsWith(base + '\\')) return file.slice(base.length + 1);
  }
  return tildePath(file);
}

/** Título da nota ensinada: a primeira linha, cortada em 80 caracteres; o texto inteiro vai no corpo. */
export function taughtTitle(text: string): string {
  const first = text.trim().split('\n')[0].trim();
  return first.length > 80 ? `${first.slice(0, 79).trimEnd()}…` : first;
}

/** Quem preparou o rascunho da equipe: `null` = o dono. */
export function draftSource(source: string | null): string {
  return source ? m.mobile_memory_draft_by_agent({ agent: agentName(source) }) : m.mobile_memory_draft_by_you();
}

/** O servidor recusa publicar sem título, decisão e justificativa. */
export function draftReady(draft: Pick<TeamDraft, 'title' | 'body' | 'rationale'>): boolean {
  return !!(draft.title.trim() && draft.body.trim() && draft.rationale.trim());
}

/** Texto do erro de uma ação da equipe, pelo código do servidor. */
export function teamFailure(error: unknown): string {
  const { code, status } = (error as { code?: string; status?: number } | null) ?? {};
  if (code === 'memory_invalid') return m.memory_team_invalid();
  if (code === 'memory_conflict' || code === 'memory_scope_changed' || status === 409) return m.memory_team_conflict();
  if (code === 'memory_unknown_project' || status === 401 || status === 403) return m.memory_team_denied();
  return m.memory_team_failure();
}
