import { memoryDayText, memoryRefused, memoryUnreadable, syncProblem, tildePath, type MemoryConfig, type MemoryLink, type MemoryModelOption, type MemoryProject, type SummaryMode } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { hhmm } from '../assistant/model';

/** Tons de etiqueta (`Tag` das peças da página). */
export type TagToneName = 'accent' | 'ok' | 'warn' | 'error' | 'plain';

/** As seis opções de "Quem anota", na ordem do mock. */
export type WriterId = 'dream_api' | 'openrouter' | 'claude' | 'codex' | 'session' | 'manual';
export const WRITERS: readonly WriterId[] = ['dream_api', 'openrouter', 'claude', 'codex', 'session', 'manual'];

export function writerMode(id: WriterId): SummaryMode {
  return id === 'claude' || id === 'codex' ? { harness: { provider: id } } : id;
}

/** Opção marcada pelo modo gravado: conta de um provedor marca a dele; chave de API escolhida, o da Anthropic. */
export function writerOf(mode: SummaryMode): WriterId {
  if (typeof mode === 'string') return mode === 'api' ? 'dream_api' : mode;
  return 'harness' in mode ? mode.harness.provider : mode.account.provider;
}

type Availability = Pick<MemoryConfig, 'dream_api_available' | 'openrouter_available' | 'claude_harness_available' | 'codex_harness_available'>;
/** Servidor antigo não informa os modos novos: sem o campo, a opção fica indisponível. */
export function writerAvailable(id: WriterId, config: Availability): boolean {
  switch (id) {
    case 'dream_api': return config.dream_api_available === true;
    case 'openrouter': return config.openrouter_available === true;
    case 'claude': return config.claude_harness_available === true;
    case 'codex': return config.codex_harness_available === true;
    default: return true;
  }
}

/** Modelos de quem anota agora; quem não chama modelo (sessão, ninguém) fica sem a linha. */
export function writerModels(config: Pick<MemoryConfig, 'summary' | 'summary_models'>): MemoryModelOption[] | null {
  const writer = writerOf(config.summary);
  if (writer === 'session' || writer === 'manual') return null;
  const key = config.summary === 'api' ? 'api' : writer;
  return config.summary_models?.[key] ?? [];
}

/** Projetos cujo nome ou pasta contém o texto, sem diferenciar maiúsculas. */
export function filterProjects(projects: readonly MemoryProject[], query: string): MemoryProject[] {
  const q = query.trim().toLocaleLowerCase();
  if (!q) return [...projects];
  return projects.filter((p) => p.label.toLocaleLowerCase().includes(q) || (p.path ?? '').toLocaleLowerCase().includes(q));
}

/** Linha de baixo do projeto: as notas que não puderam ser lidas ou entrar, a pausa e, com nome repetido, a pasta. */
export function projectHint(project: MemoryProject, repeated: boolean): string | undefined {
  const where = tildePath(project.path ?? project.dir);
  const hint = project.paused ? m.mobile_memory_project_paused({ where }) : repeated ? where : null;
  return [memoryUnreadable(project.unreadable), memoryRefused(project.refused), hint].filter(Boolean).join(' · ') || undefined;
}

/** Estado de uma máquina ligada na sincronização: em dia, quantas notas esperam ou o aguardo do aceite. */
export function linkState(link: Pick<MemoryLink, 'approved' | 'pending' | 'problem' | 'blocked' | 'refused'>): { text: string; tone: 'ok' | 'warn' } {
  // Aprovação que não se leu não é aguardo do aceite.
  if (link.problem === 'approval') return { text: m.mobile_memory_machine_problem(), tone: 'warn' };
  if (!link.approved) return { text: m.mobile_memory_machine_waiting_approval(), tone: 'warn' };
  // Quem respondeu que não recebe as notas não está só com notas esperando.
  if (link.problem === 'refused') return { text: m.mobile_memory_machine_problem(), tone: 'warn' };
  if (link.pending > 0) return { text: m.mobile_memory_machine_pending({ n: link.pending }), tone: 'warn' };
  if (syncProblem(link.problem, link.blocked)) return { text: m.mobile_memory_machine_problem(), tone: 'warn' };
  if (link.refused) return { text: link.refused === 1 ? m.mobile_memory_machine_left_out_one() : m.mobile_memory_machine_left_out({ n: link.refused }), tone: 'warn' };
  return { text: m.mobile_memory_machine_ok(), tone: 'ok' };
}

/** Quantas máquinas não estão em dia: esperando aprovação, notas ou com problema. */
export const machinesToCheck = (links: readonly Parameters<typeof linkState>[0][]) => links.filter((link) => linkState(link).tone === 'warn').length;

/** Quantas máquinas ainda têm notas a receber. */
export const machinesWaiting = (links: readonly Pick<MemoryLink, 'approved' | 'pending' | 'problem'>[]) => links.filter((link) => link.approved && link.pending > 0 && link.problem !== 'refused').length;

/** "01:02" hoje; "ontem", "há N dias" ou a data antes disso. `at` em segundos Unix. */
export function activityTime(at: number, now = new Date()): string {
  const when = new Date(at * 1000);
  return when.toDateString() === now.toDateString() ? hhmm(when) : memoryDayText(at, now);
}

/** Quanto da barra do teto do mês fica cheio (0 a 100); teto zero deixa a barra vazia, como no desktop. */
export function capFillPercent(spent: number, cap: number): number {
  return cap > 0 ? Math.min(100, Math.max(0, (spent / cap) * 100)) : 0;
}

/** "US$ 3,40" no formato do idioma do app. */
export function usd(value: number, locale: string): string {
  return new Intl.NumberFormat(locale, { style: 'currency', currency: 'USD' }).format(value);
}
