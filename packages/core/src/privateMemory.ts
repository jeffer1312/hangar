import { apiFetchForServer } from './api';
import { dreamNotesText, type DreamRunSummary } from './dream';
import { providerName } from './format';
import { intlLocale } from './i18n';
import * as m from './paraglide/messages';
import type { MemorySync, SyncCommand } from './memorySync';
import { checkedTeamStatus, teamCommand, type TeamBinding, type TeamRequest, type TeamStatus } from './memoryTeam';
import type { Server } from './servers';
import { EFFORT_LEVELS } from './sessionOptions';
import { rotuloModelo } from './statusline';
import type { AggSession } from './types';

export type SummaryMode = 'manual' | 'session' | 'api' | 'dream_api' | 'openrouter'
  | {harness: {provider: 'claude' | 'codex'}}
  | {account: {provider: 'claude' | 'codex'; account: string}};
export interface MemoryConfig {
  enabled: boolean;
  generation: number;
  capture_since: number;
  summary: SummaryMode;
  api_available?: boolean;
  api_id?: string | null;
  api_label?: string | null;
  dream_api_available?: boolean;
  openrouter_available?: boolean;
  claude_harness_available?: boolean;
  codex_harness_available?: boolean;
  /** Busca por texto e significado em todos os projetos. */
  semantic?: boolean;
  semantic_available?: boolean;
  first_prompt?: boolean;
  /** `null` = o padrão do modo; o efetivo vem em `effective_summary_model`. */
  summary_model?: string | null;
  effective_summary_model?: string | null;
  /** `null` = o padrão do modelo. */
  summary_effort?: string | null;
  summary_fallback?: MemorySummaryFallback | null;
  effective_summary_fallback_model?: string | null;
  summary_models?: MemorySummaryModels;
  /** `null` = pasta padrão; a usada vem em `effective_storage_dir`. */
  storage_dir?: string | null;
  effective_storage_dir?: string;
}
export interface MemorySummaryFallback { provider: string; model?: string | null }
/** `latest`: apelido que segue a versão mais nova; `false`, versão fixa. Só os modelos do Claude trazem `name`, `latest` e `efforts`. */
export interface MemoryModelOption { id: string; label: string; name?: string; latest?: boolean; efforts?: string[] }
export type MemorySummaryModels = Partial<Record<'dream_api' | 'openrouter' | 'claude' | 'codex' | 'api', MemoryModelOption[]>>;
export interface MemoryConfigChange {
  enabled: boolean;
  summary?: SummaryMode;
  /** Texto vazio volta ao padrão do modo. */
  summary_model?: string;
  /** Texto vazio volta ao padrão do modelo. */
  summary_effort?: string;
  /** `provider` vazio tira o plano B. */
  summary_fallback?: { provider: string; model?: string };
  api_id?: string;
  /** Texto vazio volta à pasta padrão; `~/` é a pasta pessoal do servidor. */
  storage_dir?: string;
  semantic?: boolean;
  first_prompt?: boolean;
}

/** Servidor antigo manda só `id` e `label`, e também não guarda o esforço. */
export const hasClaudeVersions = (options: readonly MemoryModelOption[] | undefined): options is MemoryModelOption[] =>
  !!options?.some((o) => o.latest !== undefined);

/** O modelo gravado; o que saiu da lista é versão fixa e aceita qualquer nível. */
export const claudeModelOf = (options: readonly MemoryModelOption[], id: string): MemoryModelOption =>
  options.find((o) => o.id === id) ?? { id, label: rotuloModelo(id), name: rotuloModelo(id), latest: false, efforts: [...EFFORT_LEVELS.claude] };

/** Trocar o modelo devolve ao padrão (`''`) o esforço que o novo não aceita. */
export function claudeModelPatch(options: readonly MemoryModelOption[], id: string, effort: string | null | undefined): { model: string; effort?: string } {
  return effort && !claudeModelOf(options, id).efforts?.includes(effort) ? { model: id, effort: '' } : { model: id };
}

export interface MemoryNote {
  id: string;
  revision: number;
  title: string;
  body: string;
  kind: 'note' | 'decision' | 'solution' | 'summary' | 'inbox';
  validity: 'current' | 'superseded' | 'invalid' | 'conflicted';
  pinned: boolean;
  updated_at: string;
  evidence?: string | null;
  links?: string[];
  backlinks?: string[];
}
export interface MemorySemantic {
  enabled: boolean;
  available: boolean;
  state: 'off' | 'no_key' | 'indexing' | 'ready' | 'paused' | 'unavailable' | 'suspended' | 'quota' | 'invalid_key';
  indexed: number;
  total: number;
  profile: string;
  consent_id: string;
}
export interface MemoryResults {
  notes: MemoryNote[];
  paused: boolean;
  scope_id: string;
  sync_supported?: boolean;
  team_supported?: boolean;
  semantic?: MemorySemantic;
  search_mode?: 'text' | 'hybrid' | 'identifier';
}

export function memorySemanticDescription(status: MemorySemantic) {
  switch (status.state) {
    case 'off': return status.available ? m.memory_semantic_off() : m.memory_semantic_no_key();
    case 'no_key': return m.memory_semantic_no_key();
    case 'indexing': return m.memory_semantic_indexing({ indexed: status.indexed, total: status.total });
    case 'ready': return m.memory_semantic_ready({ indexed: status.indexed, total: status.total });
    case 'paused': return m.memory_semantic_paused();
    case 'quota': return m.memory_semantic_quota();
    case 'invalid_key': return m.memory_semantic_invalid_key();
    case 'suspended': return m.memory_semantic_suspended();
    default: return m.memory_beta_local();
  }
}


/** `unreadable`: as versões que não puderam ser lidas; servidor antigo não manda. */
export interface MemoryHistory { notes: MemoryNote[]; unreadable?: number[] }
/** `not_restored`: as cópias que não voltaram ao projeto; repetir o pedido tenta só elas. */
export interface MemoryUndone { undone: true; not_restored?: string[] }
export interface MemoryScope { session: string; lifecycle_id: string }
/** `skipped_notes`: só na prévia de uma pasta do Claude Code; com nenhuma nota boa, `entries` vem vazia. */
export interface MemoryPreview { digest: string; entries: Pick<MemoryNote, 'id' | 'title' | 'body'>[]; skipped_notes?: MemorySkippedNote[] }
/** `batch` vazio = nada entrou, nada a desfazer. */
export interface MemoryImported { batch: string; imported: number; skipped_notes?: MemorySkippedNote[] }

export function memoryCorrection(note: MemoryNote | null, title: string, body: string) {
  if (!note) return {title, body};
  const {id, revision: expected_revision, pinned, kind, validity, evidence} = note;
  return {title, body, id, expected_revision, pinned, kind, validity, evidence};
}

const configPath = '/api/memory/config';

export async function memorySettings(server: Server, patch?: MemoryConfigChange): Promise<MemoryConfig> {
  const config = await apiFetchForServer<MemoryConfig>(server, configPath, patch && {method:'PUT', body: JSON.stringify(patch)});
  if (typeof config?.enabled !== 'boolean' || !Number.isSafeInteger(config.generation) || !config.summary) throw new Error('memory_invalid');
  return config;
}

/** O corpo recebe só a identidade comprovada. A pasta é determinada no servidor. */
export function projectMemory(server: Server, scope: MemoryScope) {
  // O vínculo pode mudar sem trocar a vida da sessão. Só uma recarga adota outro projeto.
  let scopeId: string | undefined;
  const changed = () => Object.assign(new Error('memory_scope_changed'), { code: 'memory_scope_changed' });
  const post = async <T>(action: string, params: object = {}, timeoutMs?: number): Promise<T> => {
    if (!scopeId && action !== 'search') throw changed();
    const result = await apiFetchForServer<T & {scope_id: string}>(server, '/api/memory', {
      method: 'POST', body: JSON.stringify({action, session: scope.session, lifecycle_id: scope.lifecycle_id, scope_id: scopeId, ...params}),
    }, timeoutMs);
    if (typeof result?.scope_id !== 'string' || !result.scope_id || (scopeId && result.scope_id !== scopeId)) throw changed();
    scopeId = result.scope_id;
    return result;
  };
  return {
    search: (query:string, submitted?:MemorySemantic) => post<MemoryResults>('search',{
      query, limit:30,
      query_consent: query.trim() && submitted?.enabled && submitted.consent_id ? submitted.consent_id : undefined,
    }),
    sync: (command:SyncCommand) => post<MemorySync>('sync', {command}),
    semanticStatus: () => post<{semantic:MemorySemantic}>('semantic_status'),
    team: async (request:TeamRequest, binding:TeamBinding | null) =>
      checkedTeamStatus(await post<TeamStatus>('team', {command:teamCommand(request,binding)}, 90_000)),
    read: (id:string) => post<{note:MemoryNote}>('read',{id}),
    history: (id:string) => post<MemoryHistory>('history',{id}),
    save: (note:ReturnType<typeof memoryCorrection>) => post<{note:MemoryNote}>('save',{note}),
    forget: (note:MemoryNote) => post<{deleted:true}>('forget',{id:note.id,expected_revision:note.revision,confirm:true}),
    pause: (paused:boolean) => post<{paused:boolean; semantic?:MemorySemantic}>('pause',{paused}),
    preview: (markdown:string) => post<MemoryPreview>('preview',{markdown}),
    import: (markdown:string,digest:string,selected:string[]) => post<MemoryImported>('import',{markdown,digest,selected}),
    undo: (batch:string) => post<{undone:true}>('undo_import',{batch}),
    export: () => post<{markdown:string}>('export'),
  };
}

export type MemoryLayerId = 'pessoal' | 'conhecimento';
/** Lugar da página do dono: uma camada ou um projeto desta máquina pelo id. */
export type MemoryPlaceId = MemoryLayerId | `projeto:${string}`;
export const projectPlace = (id: string): `projeto:${string}` => `projeto:${id}`;

/** Nota que o servidor deixou fora da lista e da busca; `reason` é um código curto. */
export interface MemoryUnreadable { id: string; reason: string }
/** "1 nota não pôde ser lida: notes/x"; `null` sem nenhuma ou em servidor antigo. */
export function memoryUnreadable(notes?: readonly MemoryUnreadable[]): string | null {
  if (!notes?.length) return null;
  const names = notes.slice(0, 3).map((note) => note.id).join(', ') + (notes.length > 3 ? '…' : '');
  return notes.length === 1 ? m.memory_unreadable_one({ notes: names }) : m.memory_unreadable_many({ n: notes.length, notes: names });
}

/** Nota que ficou fora da importação; `file` é o arquivo ou o título dela e `reason`, um código curto. `source`, a pasta de
 *  origem, vem vazia quando quem não abriu foi o lugar no destino. */
export interface MemorySkippedNote { source: string; file: string; reason: string }
const SKIPPED_REASON: Record<string, () => string> = {
  too_large: () => m.memory_claude_skipped_too_large(),
  not_text: () => m.memory_claude_skipped_not_text(),
  invalid: () => m.memory_claude_skipped_invalid(),
  io: () => m.memory_claude_skipped_io(),
  destination_unreadable: () => m.memory_claude_skipped_destination_unreadable(),
};
const SKIPPED_MAX = 5;
/** "Ficaram de fora: .claude/-home-hangar/a.md (grande demais)."; vazio sem nenhum ou em servidor antigo. Contas diferentes
 *  têm arquivos de mesmo nome no mesmo projeto: a pasta de origem diz qual é. */
export function memoryClaudeSkipped(projects: readonly Pick<MemoryClaudeImportedProject, 'project_label' | 'skipped_notes'>[]): string {
  const all = projects.flatMap((x) => (x.skipped_notes ?? []).map((note) =>
    `${note.source || x.project_label}/${note.file} (${SKIPPED_REASON[note.reason]?.() ?? note.reason})`));
  if (!all.length) return '';
  const files = all.slice(0, SKIPPED_MAX).join(', ');
  const rest = all.length - SKIPPED_MAX;
  return m.memory_claude_skipped({ files: rest > 0 ? m.memory_claude_skipped_more({ files, n: rest }) : files });
}

const REFUSED_REASONS: Record<string, () => string> = {
  bad_content: () => m.memory_refused_bad_content(),
  bad_id: () => m.memory_refused_bad_id(),
  taken: () => m.memory_refused_taken(),
  folder: () => m.memory_refused_folder(),
  not_a_file: () => m.memory_refused_folder(),
  io: () => m.memory_refused_io(),
};
/** "A versão de outra máquina não entrou: notes/x (motivo)"; a nota pode abrir normal na versão de antes. */
export function memoryRefused(notes?: readonly MemoryUnreadable[]): string | null {
  if (!notes?.length) return null;
  const names = notes.slice(0, 3).map((note) => `${note.id} (${(REFUSED_REASONS[note.reason] ?? m.memory_refused_other)()})`).join(', ') + (notes.length > 3 ? '…' : '');
  return notes.length === 1 ? m.memory_refused_one({ notes: names }) : m.memory_refused_many({ n: notes.length, notes: names });
}

export interface MemoryProject {
  id: string;
  label: string;
  path?: string;
  /** Pasta dos .md na máquina do servidor. */
  dir: string;
  count: number;
  paused: boolean;
  last_at: string | null;
  unreadable?: MemoryUnreadable[];
  /** Versões de outra máquina que esta recusou; ausente em servidor antigo. */
  refused?: MemoryUnreadable[];
}
/** A busca por significado de todos os projetos: o estado da maior parte, as notas somadas e quem está falhando. */
export interface MemorySemanticOverview {
  state: MemorySemantic['state'];
  indexed: number;
  total: number;
  /** Os nomes dos projetos que falham. */
  failing?: string[];
  /** A tentativa mais próxima entre os que falham (RFC 3339, UTC). */
  retry_at?: string;
}

/** Em que projetos a busca por significado está falhando e quando o servidor tenta de novo; `null` sem falha. */
export function memorySemanticFailing({ failing, retry_at }: MemorySemanticOverview): string | null {
  if (!failing?.length) return null;
  const names = failing.slice(0, 3).join(', ');
  const projects = failing.length > 3 ? m.memory_semantic_failing_more({ projects: names, n: failing.length - 3 }) : names;
  const at = new Date(retry_at ?? NaN);
  if (!(at.getTime() > Date.now())) return m.memory_semantic_failing({ projects });
  return m.memory_semantic_failing_at({ projects, time: at.toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' }) });
}
/** Um vínculo com a memória de uma empresa; `org_name` = o identificador quando o Connect não responde. */
export interface MemoryTeamOrg { org: string; org_name: string; name: string }
export interface MemoryPlaces {
  layers: { id: MemoryLayerId; count: number; unreadable?: MemoryUnreadable[]; refused?: MemoryUnreadable[] }[];
  team: { drafts: number; orgs: MemoryTeamOrg[] };
  semantic: MemorySemanticOverview;
  /** Do movimento mais novo para o mais velho. */
  projects: MemoryProject[];
  storage_dir: string;
  team_supported: boolean;
  sync_supported: boolean;
}
/** `reads` = leitura e acerto da consulta automática; `shown` = posta no início da conversa. `last_at` em segundos Unix. */
export interface MemoryNoteUses { reads: number; shown: number; last_at: number | null; last_provider: string | null }
export type MemoryPlaceNote = MemoryNote & { uses: MemoryNoteUses };
export type MemoryListSort = 'recent' | 'used' | 'never';
export interface MemoryListQuery { sort?: MemoryListSort; kind?: MemoryNote['kind']; query?: string; offset?: number; limit?: number }
export interface MemoryPlaceList {
  notes: MemoryPlaceNote[];
  total: number;
  next_offset?: number;
  search_mode: 'text' | 'identifier';
  paused?: boolean;
  /** Com texto, a busca para num teto: `total` é um mínimo, não a conta exata. */
  total_capped?: boolean;
}
export interface MemoryPlaceRead {
  note: MemoryNote;
  /** Caminho absoluto do .md na máquina do servidor. */
  file: string;
  /** `days` = os últimos 7 dias, do mais velho para hoje. */
  uses: MemoryNoteUses & { days: number[] };
}
/** Origem de uma prévia: Markdown colado, OKF, projeto do Claude Code (só projeto) e tema (só Conhecimento). */
export interface MemoryImportSource { markdown?: string; okf_base64?: string; claude_project?: string; topic?: string }

export interface MemoryStats {
  notes: { total: number; new_week: number; daily: number[] };
  uses: { search: number; read: number; empty: number; daily: number[] };
  /** `null` = a máquina que sonha não respondeu. */
  dreams: { runs: number; notes_changed: number; daily: number[] } | null;
  /** `cap_known: false` = máquina que sonha de versão anterior: o teto é desconhecido, não ausente. */
  month: { key_usd: number; account_usd: number; cap_known: boolean; cap_usd?: number;
    /** US$ das rodadas por dia local, do mais velho para hoje. */
    daily: number[] } | null;
}
export type MemoryActivityKind = 'dream' | 'agent_read' | 'agent_search' | 'agent_save' | 'agent_forget' | 'agent_recall'
  | 'owner_taught' | 'owner_imported' | 'owner_forgot';
export interface MemoryActivityItem {
  /** Segundos Unix. */
  at: number;
  kind: MemoryActivityKind;
  provider?: string;
  project_label?: string;
  title?: string;
  hits?: number;
  run_id?: string;
  /** Só na rodada do sonho: o resumo dela, como em `/api/dream/runs`. */
  projects?: DreamRunSummary['projects'];
  cost_usd?: DreamRunSummary['cost_usd'];
  notes?: DreamRunSummary['notes'];
}
export interface MemoryActivity { items: MemoryActivityItem[]; dream_unavailable?: true }

const ownerJson = (body: unknown): RequestInit => ({ method: 'POST', body: JSON.stringify(body) });

export const memoryPlaces = (server: Server) => apiFetchForServer<MemoryPlaces>(server, '/api/memory/places');
export const memoryStats = (server: Server, days = 7) =>
  apiFetchForServer<MemoryStats>(server, `/api/memory/stats?days=${days}`);
export const memoryActivity = (server: Server, limit = 20) =>
  apiFetchForServer<MemoryActivity>(server, `/api/memory/activity?limit=${limit}`);

export interface MemoryClaudeSource {
  /** `<conta>/<pasta>`, ex.: `.claude/-home-user-app`. */
  source_id: string;
  account: string;
  folder: string;
  label: string;
  project_label: string;
  resolved_cwd?: string;
  note_count: number;
  matches_current: boolean;
}
export interface MemoryClaudeGroup {
  project_id: string;
  project_label: string;
  resolved_cwd?: string;
  total_notes: number;
  existing_notes: number;
  sources: MemoryClaudeSource[];
}
export interface MemoryClaudeImportedProject {
  /** Vazio quando a pasta do projeto não pôde ser resolvida; `error` diz por quê. */
  project_id: string;
  project_label: string;
  imported: number;
  skipped: number;
  batch: string;
  failed_sources?: string[];
  skipped_notes?: MemorySkippedNote[];
  /** A camada em que o lote entrou; ausente no projeto. */
  layer?: MemoryLayerId;
  error?: string;
}
export interface MemoryClaudeImport {
  imported_notes: number;
  projects: MemoryClaudeImportedProject[];
  /** Origens escolhidas que sumiram do disco; nada delas entrou. */
  missing_sources?: string[];
}

/** Pastas de memória do Claude Code em todas as contas, agrupadas pelo projeto de destino. */
export const memoryClaudeSources = (server: Server) =>
  apiFetchForServer<{ groups: MemoryClaudeGroup[] }>(server, '/api/memory/claude/sources');
/** Sem `sources`, importa todas as origens. */
export const memoryClaudeImport = (server: Server, sources?: string[]) =>
  apiFetchForServer<MemoryClaudeImport>(server, '/api/memory/claude/import',
    ownerJson(sources ? { sources } : { all: true }), 120_000);

type PlacePost = <T>(action: string, params?: object, timeoutMs?: number) => Promise<T>;

function placeApi(post: PlacePost) {
  return {
    list: (query: MemoryListQuery = {}) => post<MemoryPlaceList>('list', query),
    search: (query: string, limit?: number) =>
      post<{ notes: MemoryPlaceNote[]; search_mode: 'text' | 'identifier'; paused?: boolean }>('search', { query, limit }),
    read: (id: string) => post<MemoryPlaceRead>('read', { id }),
    history: (id: string) => post<MemoryHistory>('history', { id }),
    /** `topic`: tema da nota nova do Conhecimento (`rust`, `kubectl`). */
    save: (note: ReturnType<typeof memoryCorrection>, topic?: string) =>
      post<{ note: MemoryNote }>('save', { note: topic === undefined ? note : { ...note, topic } }),
    forget: (note: Pick<MemoryNote, 'id' | 'revision'>) =>
      post<{ deleted: true }>('forget', { id: note.id, expected_revision: note.revision, confirm: true }),
    pin: (note: Pick<MemoryNote, 'id' | 'revision'>, pinned: boolean) =>
      post<{ note: MemoryNote }>('pin', { id: note.id, pinned, expected_revision: note.revision }),
    export: () => post<{ markdown: string }>('export'),
    preview: (source: MemoryImportSource) => post<MemoryPreview>('preview', source),
    import: (source: MemoryImportSource, digest: string, selected: string[]) =>
      post<MemoryImported>('import', { ...source, digest, selected }),
    undo: (batch: string) => post<MemoryUndone>('undo_import', { batch }),
  };
}

function projectPlaceApi(post: PlacePost) {
  return {
    ...placeApi(post),
    pause: (paused: boolean) => post<{ paused: boolean; semantic?: MemorySemantic }>('pause', { paused }),
    /** Sem `replace`, um rascunho que já existe falha com `memory_team_draft_exists` ([teamDraftExists]). */
    share: async (id: string, replace = false) => checkedTeamStatus(await post<TeamStatus>('share', { id, replace }, 90_000)),
    sync: (command: SyncCommand) => post<MemorySync>('sync', { command }),
  };
}
export type MemoryLayerPlaceApi = ReturnType<typeof placeApi>;
export type MemoryProjectPlaceApi = ReturnType<typeof projectPlaceApi>;

/** Notas de um lugar pela página do dono, sem sessão. Nas camadas, os ids vêm e vão qualificados (`pessoal:x`);
 *  pausa, equipe e sincronização são só de projeto. */
export function memoryPlace(server: Server, place: `projeto:${string}`): MemoryProjectPlaceApi;
export function memoryPlace(server: Server, place: MemoryLayerId): MemoryLayerPlaceApi;
export function memoryPlace(server: Server, place: MemoryPlaceId): MemoryLayerPlaceApi | MemoryProjectPlaceApi;
export function memoryPlace(server: Server, place: MemoryPlaceId) {
  const post: PlacePost = <T>(action: string, params: object = {}, timeoutMs?: number) =>
    apiFetchForServer<T>(server, '/api/memory/place', ownerJson({ place, action, ...params }), timeoutMs);
  return place.startsWith('projeto:') ? projectPlaceApi(post) : placeApi(post);
}

/** O projeto já tem rascunho da equipe: a tela pergunta antes de substituir. */
export const teamDraftExists = (error: unknown) => (error as { code?: unknown } | null)?.code === 'memory_team_draft_exists';

/** Nome do lugar na página; projeto fora da lista sai como desconhecido. */
export function memoryPlaceName(place: MemoryPlaceId, projects: Pick<MemoryProject, 'id' | 'label'>[] = []) {
  if (place === 'pessoal') return m.memory_page_place_personal();
  if (place === 'conhecimento') return m.memory_page_place_knowledge();
  const id = place.slice('projeto:'.length);
  return projects.find((project) => project.id === id)?.label || m.memory_page_place_unknown();
}

const localDay = (at: Date) => new Date(at.getFullYear(), at.getMonth(), at.getDate()).getTime();

/** "hoje", "ontem", "há N dias" na semana; antes disso, a data. `at` em segundos Unix. */
export function memoryDayText(at: number, now = new Date()) {
  const when = new Date(at * 1000);
  const days = Math.round((localDay(now) - localDay(when)) / 86_400_000);
  if (days <= 0) return m.memory_page_today();
  if (days === 1) return m.memory_page_yesterday();
  if (days < 7) return m.memory_page_days_ago({ n: days });
  return when.toLocaleDateString(intlLocale());
}

/** "Lida N vezes · a última hoje, pelo Claude"; sem leitura, "Nenhum agente leu ainda". */
export function memoryUsesText(uses: Pick<MemoryNoteUses, 'reads' | 'last_at' | 'last_provider'>, now = new Date()) {
  if (!uses.reads) return m.memory_page_reads_none();
  const reads = uses.reads === 1 ? m.memory_page_reads_one() : m.memory_page_reads_many({ n: uses.reads });
  if (!uses.last_at) return reads;
  const when = memoryDayText(uses.last_at, now);
  return uses.last_provider
    ? m.memory_page_reads_last_by({ reads, when, agent: agentName(uses.last_provider) })
    : m.memory_page_reads_last({ reads, when });
}

/** Nome do agente pelo provider; providerName põe "Claude" em provider desconhecido, e aqui o nome cru é mais honesto. */
export function agentName(provider: string) {
  const name = providerName(provider as AggSession['provider']);
  return name === providerName('claude') && provider !== 'claude' ? provider : name;
}

/** Pasta da casa do usuário como `~` (`~/pessoal/hangar`); Linux, macOS e Windows. */
export function tildePath(path: string): string {
  return path.replace(/^(\/home\/[^/]+|\/Users\/[^/]+|[A-Za-z]:\\Users\\[^\\]+)(?=$|[\\/])/, '~');
}

/**
 * "De onde veio" a nota: o resumo de uma conversa grava `{provider, conversation}` em JSON, a importação grava
 * "Importação <lote>"; o resto é texto livre e aparece como está.
 */
export function memoryEvidenceText(evidence: string | null | undefined): string {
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

/** Uma linha da atividade: `lead` em negrito, `sep` e o resto. A rodada do sonho traz o que mudou quando o servidor manda. */
export function memoryActivityLine(item: MemoryActivityItem): { lead: string; sep: string; rest: string } {
  return { ...activityParts(item), sep: item.kind === 'dream' ? ' · ' : ' ' };
}

function activityParts(item: MemoryActivityItem): { lead: string; rest: string } {
  const quoted = item.title ? m.mobile_memory_act_quoted({ text: item.title }) : '';
  const agent = item.provider ? agentName(item.provider) : m.mobile_memory_act_agent();
  switch (item.kind) {
    case 'dream': {
      const notes = item.notes ? dreamNotesText(item.notes) : '';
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

/** Hábitos aprendidos com o que o dono pede: `GET` e `POST /api/memory/habits`, só do dono. */
export type MemoryHabitsEngine = { kind: 'openrouter'; model: string } | { kind: 'claude' } | { kind: 'writer' };
export interface MemoryHabit {
  /** Id do projeto, ou `global`. */
  place: string;
  /** `null` = vale em todos os projetos. */
  project: string | null;
  id: string;
  trigger: string;
  text: string;
  state: 'watching' | 'active';
  /** De 0 a 1. */
  confidence: number;
  /** Conversas em que o dono disse. */
  sessions: number;
  quote: string | null;
  /** Segundos Unix. */
  last_seen: number;
  /** Aberturas de conversa que o receberam. */
  delivered: number;
  other_projects: number;
}
export interface MemoryHabits {
  enabled: boolean;
  engine: MemoryHabitsEngine;
  default_model: string;
  /** `null` = sem limite. */
  month_cap_usd: number | null;
  month_usd: number;
  capped: boolean;
  openrouter_available: boolean;
  claude_available: boolean;
  writer_available: boolean;
  last_at: number | null;
  problem: 'provider' | 'reply' | null;
  habits: MemoryHabit[];
  groups: { place: string; project: string | null; ids: string[] }[];
}
type HabitRef = Pick<MemoryHabit, 'place' | 'id'>;
export type MemoryHabitsAction =
  /** `month_cap_usd: 0` = sem limite. */
  | { action: 'configure'; enabled?: boolean; engine?: MemoryHabitsEngine; month_cap_usd?: number }
  | ({ action: 'edit'; trigger: string; text: string } & HabitRef)
  | ({ action: 'approve' | 'everywhere' | 'delete' } & HabitRef);

export const memoryHabits = (server: Server) => apiFetchForServer<MemoryHabits>(server, '/api/memory/habits');
export const memoryHabitsAct = (server: Server, action: MemoryHabitsAction) =>
  apiFetchForServer<MemoryHabits>(server, '/api/memory/habits', ownerJson(action));
export const memoryHabitSkillDraft = (server: Server, place: string, ids: string[]) =>
  apiFetchForServer<{ name: string; content: string }>(server, '/api/memory/habits', ownerJson({ action: 'skill_draft', place, ids }));
export const memoryHabitSkillSave = (server: Server, skill: { place: string; ids: string[]; name: string; content: string }) =>
  apiFetchForServer<{ path: string }>(server, '/api/memory/habits', ownerJson({ action: 'skill_save', ...skill }));
