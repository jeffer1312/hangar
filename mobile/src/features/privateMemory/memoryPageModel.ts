import {
  dreamNotesText, memoryDayText, providerName, type DreamRunSummary, type MemoryActivityItem, type MemoryConfig, type MemoryLink,
  type MemoryModelOption, type MemoryProject, type SummaryMode,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { hhmm } from '../assistant/model';

/** Tons de etiqueta (`Tag` das peças da página). */
export type TagToneName = 'accent' | 'ok' | 'warn' | 'plain';

/** Os seis blocos de "Quem anota", na ordem do mock. */
export type WriterId = 'dream_api' | 'openrouter' | 'claude' | 'codex' | 'session' | 'manual';
export const WRITERS: readonly WriterId[] = ['dream_api', 'openrouter', 'claude', 'codex', 'session', 'manual'];

export function writerMode(id: WriterId): SummaryMode {
  return id === 'claude' || id === 'codex' ? { harness: { provider: id } } : id;
}

/** Bloco aceso pelo modo gravado: conta de um provedor acende o bloco dele; chave de API escolhida, o da Anthropic. */
export function writerOf(mode: SummaryMode): WriterId {
  if (typeof mode === 'string') return mode === 'api' ? 'dream_api' : mode;
  return 'harness' in mode ? mode.harness.provider : mode.account.provider;
}

type Availability = Pick<MemoryConfig, 'dream_api_available' | 'openrouter_available' | 'claude_harness_available' | 'codex_harness_available'>;
/** Servidor antigo não informa os modos novos: sem o campo, o bloco fica indisponível. */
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

/** Estado de uma máquina ligada na sincronização: em dia, quantas notas esperam ou o aguardo do aceite. */
export function linkState(link: Pick<MemoryLink, 'approved' | 'pending' | 'problem'>): { text: string; tone: 'ok' | 'warn' } {
  if (!link.approved) return { text: m.mobile_memory_machine_waiting_approval(), tone: 'warn' };
  if (link.pending > 0) return { text: m.mobile_memory_machine_pending({ n: link.pending }), tone: 'warn' };
  return { text: m.mobile_memory_machine_ok(), tone: 'ok' };
}

// providerName põe "Claude" em provider desconhecido; aqui o nome cru é mais honesto.
function agentName(provider?: string) {
  if (!provider) return m.mobile_memory_act_agent();
  const name = providerName(provider as Parameters<typeof providerName>[0]);
  return name === providerName('claude') && provider !== 'claude' ? provider : name;
}

/** "01:02" hoje; "ontem", "há N dias" ou a data antes disso. `at` em segundos Unix. */
export function activityTime(at: number, now = new Date()): string {
  const when = new Date(at * 1000);
  return when.toDateString() === now.toDateString() ? hhmm(when) : memoryDayText(at, now);
}

/**
 * Uma linha da atividade: `lead` em negrito, `sep` e o resto. A rodada do sonho traz o que mudou quando a lista de rodadas a tem.
 */
export function activityLine(item: MemoryActivityItem, runs: readonly DreamRunSummary[] = []): { lead: string; sep: string; rest: string } {
  const line = lineOf(item, runs);
  return { ...line, sep: item.kind === 'dream' ? ' · ' : ' ' };
}

function lineOf(item: MemoryActivityItem, runs: readonly DreamRunSummary[]): { lead: string; rest: string } {
  const quoted = item.title ? m.mobile_memory_act_quoted({ text: item.title }) : '';
  const agent = agentName(item.provider);
  switch (item.kind) {
    case 'dream': {
      const run = item.run_id ? runs.find((r) => r.run_id === item.run_id) : undefined;
      const notes = run ? dreamNotesText(run.notes) : '';
      const place = item.project_label ?? '';
      return { lead: m.mobile_memory_act_dream(), rest: place && notes ? `${place}: ${notes}` : place || notes };
    }
    case 'agent_search': {
      const hits = item.hits === undefined ? '' : item.hits > 0 ? m.mobile_memory_act_found({ n: item.hits }) : m.mobile_memory_act_found_none();
      return { lead: m.mobile_memory_act_searched({ agent }), rest: [quoted, hits].filter(Boolean).join(' · ') };
    }
    case 'agent_recall': return { lead: m.mobile_memory_act_recalled({ agent }), rest: quoted };
    case 'agent_read': return { lead: m.mobile_memory_act_read({ agent }), rest: quoted };
    case 'agent_save': return { lead: m.mobile_memory_act_saved({ agent }), rest: quoted };
    case 'agent_forget': return { lead: m.mobile_memory_act_forgot({ agent }), rest: quoted };
    case 'owner_taught': return { lead: m.mobile_memory_act_owner_taught(), rest: quoted };
    case 'owner_imported': return { lead: m.mobile_memory_act_owner_imported(), rest: quoted };
    case 'owner_forgot': return { lead: m.mobile_memory_act_owner_forgot(), rest: quoted };
  }
}

/** Pasta da casa do usuário como `~`, como no mock (`~/pessoal/hangar`); Linux, macOS e Windows. */
export function tildePath(path: string): string {
  return path.replace(/^(\/home\/[^/]+|\/Users\/[^/]+|[A-Za-z]:\\Users\\[^\\]+)(?=$|[\\/])/, '~');
}

/** "US$ 3,40" no formato do idioma do app. */
export function usd(value: number, locale: string): string {
  return new Intl.NumberFormat(locale, { style: 'currency', currency: 'USD' }).format(value);
}
