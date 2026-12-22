import { errorText, memoryClaudeSkipped, memoryPlaceName, projectPlace, tildePath, type MemoryClaudeGroup, type MemoryClaudeImport, type MemoryPlaceId, type MemoryPlaces,
  type MemorySkippedNote, type MemoryUndone } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

/** Notas do Claude Code que ainda não estão aqui. */
export const claudeNewNotes = (group: Pick<MemoryClaudeGroup, 'total_notes' | 'existing_notes'>) => Math.max(0, group.total_notes - group.existing_notes);

/** "Achamos 14 projetos em 3 contas". */
export function claudeSummary(groups: readonly MemoryClaudeGroup[]): string {
  const accounts = new Set(groups.flatMap((g) => g.sources.map((s) => s.account))).size;
  const projects = groups.length === 1 ? m.mobile_memory_projects_one() : m.mobile_memory_projects_many({ n: groups.length });
  return accounts === 1 ? m.mobile_memory_claude_found_one({ projects }) : m.mobile_memory_claude_found({ projects, n: accounts });
}

/** Algo que uma importação deixou de fora: uma nota, uma origem que sumiu ou, sem nenhum dos dois, o projeto. `sources` são
 *  as origens do Claude de onde viria; vazio no Markdown colado. `place` separa itens de mesmo texto: o destino, com o tema no
 *  Conhecimento, ou a origem que sumiu. */
export interface LeftOut { place: string; label: string; sources: string[]; note?: MemorySkippedNote; missing?: boolean }

/** O que não entrou, numa frase; vazio quando tudo entrou. */
export function leftOutText(items: readonly LeftOut[]): string {
  const failed = items.filter((x) => !x.note && !x.missing).map((x) => x.label);
  const missing = items.filter((x) => x.missing).length;
  return [failed.length ? m.mobile_memory_claude_failed({ projects: failed.join(', ') }) : '',
    memoryClaudeSkipped(items.flatMap((x) => (x.note ? [{ project_label: x.label, skipped_notes: [x.note] }] : []))),
    missing ? m.mobile_memory_claude_missing({ n: missing }) : ''].filter(Boolean).join(' ');
}

const sourceIds = (groups: readonly MemoryClaudeGroup[]) => groups.flatMap((g) => g.sources.map((s) => s.source_id));

/** O que a importação do Claude deixou de fora dos grupos escolhidos. */
export function claudeLeftOut(result: MemoryClaudeImport, groups: readonly MemoryClaudeGroup[]): LeftOut[] {
  const items = result.projects.flatMap((x): LeftOut[] => {
    // O projeto que não abriu vem sem id, só com o rótulo das origens dele. Camada não tem grupo: a nota pode ter vindo de
    // qualquer origem escolhida.
    const own = x.project_id ? sourceIds(groups.filter((g) => g.project_id === x.project_id))
      : groups.flatMap((g) => g.sources).filter((s) => s.project_label === x.project_label).map((s) => s.source_id);
    const sources = own.length ? own : sourceIds(groups);
    const item = { place: x.project_id, label: x.project_label, sources };
    return [
      ...(x.error ? [item] : x.failed_sources?.length ? [{ ...item, sources: x.failed_sources }] : []),
      ...(x.skipped_notes ?? []).map((note) => ({ ...item, sources: note.source ? [note.source] : sources, note })),
    ];
  });
  return [...items, ...(result.missing_sources ?? []).map((id) => ({ place: id, label: id, sources: [id], missing: true }))];
}

/** Se uma importação do Claude que deixou `left` de fora trouxe o que uma anterior não tinha trazido. */
export function claudeEntered(groups: readonly MemoryClaudeGroup[], left: readonly LeftOut[]): (item: LeftOut) => boolean {
  const failed = new Set(left.filter((x) => !x.note).flatMap((x) => x.sources));
  const read = sourceIds(groups).filter((id) => !failed.has(id));
  // As regras do usuário (`<conta>/rules`) são lidas junto com qualquer origem da conta.
  const came = (id: string) => read.some((x) => x === id || (id.endsWith('/rules') && x.startsWith(id.slice(0, -'rules'.length))));
  return (item) => !!item.sources.length && item.sources.every(came);
}

/** Os avisos que ficam depois de mais uma importação, um grupo por importação: sai o que entrou agora, e o que ficou de fora
 *  de novo aparece só no grupo dela. */
export function keepLeftOut(was: readonly LeftOut[][], left: LeftOut[], entered: (item: LeftOut) => boolean): LeftOut[][] {
  const again = new Set(left.map((x) => `${x.place} ${leftOutText([x])}`));
  const kept = was.map((items) => items.filter((x) => !entered(x) && !again.has(`${x.place} ${leftOutText([x])}`)));
  return [...kept, left].filter((items) => items.length);
}

export interface UndoTarget { place: MemoryPlaceId; batch: string }
/** Lotes que dá para desfazer: só lugar resolvido e que importou alguma nota. */
export function undoTargets(result: MemoryClaudeImport): UndoTarget[] {
  return result.projects.filter((x) => x.project_id && x.batch && x.imported > 0)
    .map((x) => ({ place: x.layer ?? projectPlace(x.project_id), batch: x.batch }));
}

/** Lote que ainda falta desfazer, com o motivo dele. */
export interface UndoLeft extends UndoTarget { error?: string; notRestored?: string[] }
/** O que ainda falta desfazer depois de tentar cada lote. */
export function undoLeft(targets: readonly UndoTarget[], results: readonly PromiseSettledResult<MemoryUndone>[]): UndoLeft[] {
  return targets.flatMap(({ place, batch }, i): UndoLeft[] => {
    const r = results[i];
    if (r.status === 'rejected') return [{ place, batch, error: errorText(r.reason) }];
    return r.value.not_restored?.length ? [{ place, batch, notRestored: r.value.not_restored }] : [];
  });
}
/** Por que os lotes ainda não voltaram, numa frase. */
export function undoText(left: readonly UndoLeft[]): string {
  const notes = left.flatMap((x) => x.notRestored ?? []);
  return [...new Set(left.flatMap((x) => x.error ?? [])),
    ...(notes.length ? [m.memory_undo_not_restored({ notes: notes.slice(0, 3).join(', ') + (notes.length > 3 ? '…' : '') })] : [])].join(' ');
}

/** Lugares para colar ou exportar: Pessoal, Conhecimento e os projetos, na ordem da página. */
export function importTargets(places: Pick<MemoryPlaces, 'projects'>): { place: MemoryPlaceId; name: string; hint: string }[] {
  return [
    { place: 'pessoal', name: memoryPlaceName('pessoal'), hint: m.mobile_memory_personal_hint() },
    { place: 'conhecimento', name: memoryPlaceName('conhecimento'), hint: m.mobile_memory_knowledge_hint() },
    ...places.projects.map((x) => ({ place: projectPlace(x.id), name: x.label, hint: tildePath(x.path ?? x.dir) })),
  ];
}
