import { errorText, memoryClaudeSkipped, memoryPlaceName, projectPlace, tildePath, type MemoryClaudeGroup, type MemoryClaudeImport, type MemoryPlaceId, type MemoryPlaces,
  type MemoryUndone } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

/** Notas do Claude Code que ainda não estão aqui. */
export const claudeNewNotes = (group: Pick<MemoryClaudeGroup, 'total_notes' | 'existing_notes'>) => Math.max(0, group.total_notes - group.existing_notes);

/** "Achamos 14 projetos em 3 contas". */
export function claudeSummary(groups: readonly MemoryClaudeGroup[]): string {
  const accounts = new Set(groups.flatMap((g) => g.sources.map((s) => s.account))).size;
  const projects = groups.length === 1 ? m.mobile_memory_projects_one() : m.mobile_memory_projects_many({ n: groups.length });
  return accounts === 1 ? m.mobile_memory_claude_found_one({ projects }) : m.mobile_memory_claude_found({ projects, n: accounts });
}

/** O que não entrou na importação, numa frase; vazio quando tudo entrou. */
export function claudeImportFailures(result: MemoryClaudeImport): string {
  const failed = result.projects.filter((x) => x.error || x.failed_sources?.length).map((x) => x.project_label);
  const missing = result.missing_sources?.length ?? 0;
  return [failed.length ? m.mobile_memory_claude_failed({ projects: failed.join(', ') }) : '',
    memoryClaudeSkipped(result.projects),
    missing ? m.mobile_memory_claude_missing({ n: missing }) : ''].filter(Boolean).join(' ');
}

export interface UndoTarget { place: MemoryPlaceId; batch: string }
/** Lotes que dá para desfazer: só lugar resolvido e que importou alguma nota. */
export function undoTargets(result: MemoryClaudeImport): UndoTarget[] {
  return result.projects.filter((x) => x.project_id && x.batch && x.imported > 0)
    .map((x) => ({ place: x.layer ?? projectPlace(x.project_id), batch: x.batch }));
}

/** O que ainda falta desfazer depois de tentar cada lote, e por quê. */
export function undoLeft(targets: readonly UndoTarget[], results: readonly PromiseSettledResult<MemoryUndone>[]): { left: UndoTarget[]; text: string } {
  const left = targets.filter((_, i) => { const r = results[i]; return r.status === 'rejected' || !!r.value.not_restored?.length; });
  const notes = results.flatMap((r) => (r.status === 'fulfilled' ? r.value.not_restored ?? [] : []));
  const failures = new Set(results.flatMap((r) => (r.status === 'rejected' ? [errorText(r.reason)] : [])));
  return { left, text: [...failures,
    ...(notes.length ? [m.memory_undo_not_restored({ notes: notes.slice(0, 3).join(', ') + (notes.length > 3 ? '…' : '') })] : [])].join(' ') };
}

/** Lugares para colar ou exportar: Pessoal, Conhecimento e os projetos, na ordem da página. */
export function importTargets(places: Pick<MemoryPlaces, 'projects'>): { place: MemoryPlaceId; name: string; hint: string }[] {
  return [
    { place: 'pessoal', name: memoryPlaceName('pessoal'), hint: m.mobile_memory_personal_hint() },
    { place: 'conhecimento', name: memoryPlaceName('conhecimento'), hint: m.mobile_memory_knowledge_hint() },
    ...places.projects.map((x) => ({ place: projectPlace(x.id), name: x.label, hint: tildePath(x.path ?? x.dir) })),
  ];
}
