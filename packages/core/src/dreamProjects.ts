import type { DreamMode, DreamProject, DreamProjectsPatch } from './dream';
import * as m from './paraglide/messages';

// "Projetos que sonham" da página Memória: filtro, estado do "Todos" e textos, iguais em toda interface.

export type DreamFilter = 'all' | 'on' | 'off';
export const DREAM_MODES: readonly DreamMode[] = ['key', 'account'];
export const DREAM_FIRST_PAGE = 8;
export const DREAM_MORE_PAGE = 20;

/** Mudanças ainda não confirmadas por cima da lista do servidor; projeto sem mudança fica o mesmo objeto. */
export function withDreamChanges(projects: DreamProject[], changes: Record<string, DreamProjectsPatch>): DreamProject[] {
  return projects.map((p) => (changes[p.id] ? { ...p, ...changes[p.id] } : p));
}

/** O que a pessoa vê: filtro de ligados/desligados e busca no nome e na pasta, em ordem do nome e depois da pasta. */
export function visibleDreamProjects(projects: DreamProject[], filter: DreamFilter, query: string): DreamProject[] {
  const q = query.trim().toLowerCase();
  return projects.filter((p) => (filter === 'all' || (filter === 'on') === p.enabled)
    && (!q || `${p.name} ${p.path ?? ''}`.toLowerCase().includes(q)))
    .sort((a, b) => byText(a.name.toLowerCase(), b.name.toLowerCase()) || byText(a.path ?? '', b.path ?? ''));
}

// Comparação por código, sem localeCompare: a mesma ordem do desktop (Rust).
const byText = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

/** Estado do "Todos": quantos sonham, o interruptor em três estados e o modo só quando todos usam o mesmo. */
export function dreamAllSummary(visible: DreamProject[]) {
  const on = visible.filter((p) => p.enabled).length;
  const modes = new Set(visible.map((p) => p.mode));
  const checked: boolean | 'mixed' = on === 0 ? false : on === visible.length ? true : 'mixed';
  return { on, total: visible.length, checked, mode: modes.size === 1 ? [...modes][0] : null };
}

/** Nomes que aparecem em mais de um projeto: só esses mostram a pasta para desempatar. */
export function sharedDreamNames(projects: DreamProject[]): Set<string> {
  const seen = new Set<string>();
  const twice = new Set<string>();
  for (const p of projects) (seen.has(p.name) ? twice : seen).add(p.name);
  return twice;
}

/** `**trecho**` do texto traduzido vira negrito. */
export function boldParts(text: string): { text: string; bold: boolean }[] {
  return text.split(/\*\*(.+?)\*\*/).map((part, i) => ({ text: part, bold: i % 2 === 1 })).filter((part) => part.text);
}

export const dreamModeLabel = (mode: DreamMode) => (mode === 'account' ? m.dream_mode_account() : m.dream_mode_key());

/** Aviso depois de mudar vários de uma vez. */
export function dreamDoneText(change: DreamProjectsPatch, n: number): string {
  if (change.enabled !== undefined) return change.enabled ? m.mobile_memory_dream_done_all_on({ n }) : m.mobile_memory_dream_done_all_off({ n });
  return change.mode === 'account' ? m.mobile_memory_dream_done_all_account({ n }) : m.mobile_memory_dream_done_all_key({ n });
}

export const newDreamProjectsText = (enabled: boolean, mode: DreamMode) => (!enabled ? m.mobile_memory_dream_new_sub_off()
  : mode === 'account' ? m.mobile_memory_dream_new_sub_account() : m.mobile_memory_dream_new_sub_key());
