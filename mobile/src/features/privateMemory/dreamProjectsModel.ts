import { putDreamProject, putDreamProjects, type DreamMode, type DreamProject, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

// Bloco "Projetos que sonham" da página Memória: filtro, estado do "Todos", gravação em lote e textos.

export type DreamFilter = 'all' | 'on' | 'off';
export type ProjectChange = { enabled?: boolean; mode?: DreamMode };
export const DREAM_MODES: readonly DreamMode[] = ['key', 'account'];
export const FIRST_PAGE = 8;
export const MORE_PAGE = 20;
const BATCH = 1000;

/** Mudanças ainda não confirmadas por cima da lista do servidor; projeto sem mudança fica o mesmo objeto. */
export function withChanges(projects: DreamProject[], changes: Record<string, ProjectChange>): DreamProject[] {
  return projects.map((p) => (changes[p.id] ? { ...p, ...changes[p.id] } : p));
}

/** O que a pessoa vê: filtro de ligados/desligados e busca no nome e na pasta. */
export function visibleProjects(projects: DreamProject[], filter: DreamFilter, query: string): DreamProject[] {
  const q = query.trim().toLowerCase();
  return projects.filter((p) => (filter === 'all' || (filter === 'on') === p.enabled)
    && (!q || `${p.name} ${p.path ?? ''}`.toLowerCase().includes(q)));
}

/** Estado do "Todos": quantos sonham, o interruptor em três estados e o modo só quando todos usam o mesmo. */
export function allSummary(visible: DreamProject[]) {
  const on = visible.filter((p) => p.enabled).length;
  const modes = new Set(visible.map((p) => p.mode));
  const checked: boolean | 'mixed' = on === 0 ? false : on === visible.length ? true : 'mixed';
  return { on, total: visible.length, checked, mode: modes.size === 1 ? [...modes][0] : null };
}

/** Nomes que aparecem em mais de um projeto: só esses mostram a pasta para desempatar. */
export function sharedNames(projects: DreamProject[]): Set<string> {
  const seen = new Set<string>();
  const twice = new Set<string>();
  for (const p of projects) (seen.has(p.name) ? twice : seen).add(p.name);
  return twice;
}

/** `**trecho**` do texto traduzido vira negrito. */
export function boldParts(text: string): { text: string; bold: boolean }[] {
  return text.split(/\*\*(.+?)\*\*/).map((part, i) => ({ text: part, bold: i % 2 === 1 })).filter((part) => part.text);
}

export const modeLabel = (mode: DreamMode) => (mode === 'account' ? m.dream_mode_account() : m.dream_mode_key());

/** Aviso depois de mudar vários de uma vez. */
export function doneText(change: ProjectChange, n: number): string {
  if (change.enabled !== undefined) return change.enabled ? m.mobile_memory_dream_done_all_on({ n }) : m.mobile_memory_dream_done_all_off({ n });
  return change.mode === 'account' ? m.mobile_memory_dream_done_all_account({ n }) : m.mobile_memory_dream_done_all_key({ n });
}

export const newProjectsText = (enabled: boolean, mode: DreamMode) => (!enabled ? m.mobile_memory_dream_new_sub_off()
  : mode === 'account' ? m.mobile_memory_dream_new_sub_account() : m.mobile_memory_dream_new_sub_key());

/** Grava a mudança: um projeto pela rota dele, vários pela rota em lote. */
export async function saveProjects(server: Server, ids: string[], change: ProjectChange): Promise<void> {
  if (ids.length === 1) { await putDreamProject(server, ids[0], change); return; }
  try {
    for (let i = 0; i < ids.length; i += BATCH) await putDreamProjects(server, ids.slice(i, i + BATCH), change);
  } catch (e) {
    // Servidor anterior à rota em lote: um projeto por vez.
    if ((e as { status?: number } | null)?.status !== 404) throw e;
    for (const id of ids) await putDreamProject(server, id, change);
  }
}
