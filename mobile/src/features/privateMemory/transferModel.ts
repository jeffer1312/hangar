import { memoryPlaceName, projectPlace, type MemoryClaudeGroup, type MemoryClaudeImport, type MemoryPlaceId, type MemoryPlaces } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { tildePath } from './memoryPageModel';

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
    missing ? m.mobile_memory_claude_missing({ n: missing }) : ''].filter(Boolean).join(' ');
}

/** Lotes que dá para desfazer: só projeto resolvido e que importou alguma nota. */
export function undoTargets(result: MemoryClaudeImport): { project: string; batch: string }[] {
  return result.projects.filter((x) => x.project_id && x.batch && x.imported > 0).map((x) => ({ project: x.project_id, batch: x.batch }));
}

/** Lugares para colar ou exportar: Pessoal, Conhecimento e os projetos, na ordem da página. */
export function importTargets(places: Pick<MemoryPlaces, 'projects'>): { place: MemoryPlaceId; name: string; hint: string }[] {
  return [
    { place: 'pessoal', name: memoryPlaceName('pessoal'), hint: m.mobile_memory_personal_hint() },
    { place: 'conhecimento', name: memoryPlaceName('conhecimento'), hint: m.mobile_memory_knowledge_hint() },
    ...places.projects.map((x) => ({ place: projectPlace(x.id), name: x.label, hint: tildePath(x.path ?? x.dir) })),
  ];
}
