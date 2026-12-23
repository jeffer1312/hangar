import { folderPathKey, pickFolderRoot } from './api';
import type { DreamConfig, DreamMode, DreamProgress, DreamProject, DreamProjectsPatch, DreamStatus } from './dream';
import { basename, cwdParts, isHomeDir, joinList } from './format';
import * as m from './paraglide/messages';
import { tildePath } from './privateMemory';

// "Projetos que sonham" da página Memória: filtro, estado do "Todos" e textos, iguais em toda interface.

export type DreamFilter = 'all' | 'on' | 'off';
export const DREAM_MODES: readonly DreamMode[] = ['key', 'account'];
export const DREAM_FIRST_PAGE = 8;
export const DREAM_MORE_PAGE = 20;

/** O servidor recusa qualquer mudança nos projetos e nas pastas enquanto a rodada anda. */
export const isDreaming = (d: { status: Pick<DreamStatus, 'running'> | null; progress: DreamProgress | null }) => !!d.status?.running || !!d.progress;

/** Mudanças ainda não confirmadas por cima da lista do servidor; projeto sem mudança fica o mesmo objeto. */
export function withDreamChanges(projects: DreamProject[], changes: Record<string, DreamProjectsPatch>): DreamProject[] {
  return projects.map((p) => (changes[p.id] ? { ...p, ...changes[p.id] } : p));
}

/** A lista principal e a "Fora destas pastas": projeto ligado fica na principal mesmo fora delas. */
export function splitDreamProjects(projects: DreamProject[]): { main: DreamProject[]; outside: DreamProject[] } {
  const isOutside = (p: DreamProject) => !!p.outside && !p.enabled;
  return { main: projects.filter((p) => !isOutside(p)), outside: projects.filter(isOutside) };
}

/** O nome de cada pasta; quando ele se repete, o caminho, que é o que as distingue. */
export function dreamFolderLabels(folders: readonly string[]): string[] {
  const names = folders.map(basename);
  const shared = sharedDreamNames(names.map((name) => ({ name })));
  return names.map((name, i) => (shared.has(name) ? tildePath(folders[i]) : name));
}
/** "Projetos e promedico"; vazio sem pasta escolhida. */
export const dreamFolderNames = (folders: readonly string[]) => joinList(dreamFolderLabels(folders));

/** O aviso quando a procura dos projetos das pastas novas ainda anda ou não leu tudo; `null` = nada a avisar. */
export const dreamFolderScanText = (scan: DreamConfig['project_folders_scan']): string | null =>
  (scan === 'running' ? m.dream_folders_scan_running() : scan === 'partial' ? m.dream_folders_scan_partial() : null);

/** "~/Projetos, 7 projetos". */
export const dreamFolderText = (folder: string, n: number) =>
  (n === 1 ? m.dream_folders_count_one({ folder: tildePath(folder) }) : m.dream_folders_count({ folder: tildePath(folder), n }));
export const dreamFolderCountText = (folder: string, projects: readonly DreamProject[]) =>
  dreamFolderText(folder, projects.filter((p) => p.folder === folder).length);

// Raiz do disco já sem a barra do fim: vazio, a unidade ou o compartilhamento do Windows.
const ROOT = /^([A-Za-z]:|\\\\[^\\/]+([\\/][^\\/]+)?)?$/;

export interface DreamFolderSuggestion { folder: string; count: number }
/** Pastas a sugerir: as que guardam dois projetos ou mais, fora das escolhidas; `count` é quantos ficariam nela se escolhida. */
export function suggestDreamFolders(projects: readonly DreamProject[], chosen: readonly string[]): DreamFolderSuggestion[] {
  const paths = projects.flatMap((p) => (p.path ? [p.path] : []));
  const roots = chosen.map((path) => ({ path }));
  // Projeto já guardado por uma pasta escolhida continua nela, como no servidor: não conta em outra.
  const free = paths.filter((path) => !pickFolderRoot(roots, path)).map(folderPathKey);
  // A pasta de cima da pessoal (/home) guardaria a máquina inteira.
  const parents = paths.filter((path) => !isHomeDir(path)).map((path) => cwdParts(path).prefix.slice(0, -1));
  return [...new Map(parents.map((folder) => [folderPathKey(folder), folder]))]
    .filter(([, folder]) => !ROOT.test(folder) && !isHomeDir(folder) && !pickFolderRoot(roots, folder))
    .map(([key, folder]) => ({ folder, count: free.filter((path) => path === key || path.startsWith(`${key}/`)).length }))
    .filter((s) => s.count >= 2)
    .sort((a, b) => b.count - a.count || byText(a.folder, b.folder))
    .slice(0, 4);
}

/** O que a pessoa vê: filtro de ligados/desligados e busca no nome e na pasta, em ordem do nome e depois da pasta. */
export function visibleDreamProjects(projects: DreamProject[], filter: DreamFilter, query: string): DreamProject[] {
  const q = query.trim().toLowerCase();
  return projects.filter((p) => (filter === 'all' || (filter === 'on') === p.enabled)
    && (!q || `${p.name} ${p.path ?? ''}`.toLowerCase().includes(q)))
    .sort((a, b) => byText(a.name.toLowerCase(), b.name.toLowerCase()) || byText(a.path ?? '', b.path ?? ''));
}

/** Os de mais notas primeiro, depois pelo nome; sem contagem, no fim. */
export function dreamProjectsByNotes(projects: DreamProject[], notes: ReadonlyMap<string, number>): DreamProject[] {
  const count = (p: DreamProject) => notes.get(p.id) ?? -1;
  return visibleDreamProjects(projects, 'all', '').sort((a, b) => count(b) - count(a));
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
export function sharedDreamNames(projects: readonly { name: string }[]): Set<string> {
  const seen = new Set<string>();
  const twice = new Set<string>();
  for (const p of projects) (seen.has(p.name) ? twice : seen).add(p.name);
  return twice;
}

/** `**trecho**` do texto traduzido vira negrito. */
export function boldParts(text: string): { text: string; bold: boolean }[] {
  return text.split(/\*\*(.+?)\*\*/).map((part, i) => ({ text: part, bold: i % 2 === 1 })).filter((part) => part.text);
}

export const dreamModeLabel = (mode: DreamMode) => (mode === 'account' ? m.mobile_memory_pay_subscription() : m.mobile_memory_pay_api());

/** Aviso depois de mudar vários de uma vez. */
export function dreamDoneText(change: DreamProjectsPatch, n: number): string {
  if (change.enabled !== undefined) return change.enabled ? m.mobile_memory_dream_done_all_on({ n }) : m.mobile_memory_dream_done_all_off({ n });
  return change.mode === 'account' ? m.mobile_memory_dream_done_all_account({ n }) : m.mobile_memory_dream_done_all_key({ n });
}

/** `onlyFolders`: há pastas escolhidas, e só os novos delas entram. */
export function newDreamProjectsText(enabled: boolean, onlyFolders = false): string {
  const state = enabled ? m.mobile_memory_dream_new_sub_on() : m.mobile_memory_dream_new_sub_off();
  return onlyFolders ? m.dream_folders_new_only({ state }) : state;
}
