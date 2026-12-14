import { apiFetchForServer } from './api';
import type { CodexAccount } from './credenciais';
import { claudeAccountFolder } from './format';
import { intlLocale } from './i18n';
import * as m from './paraglide/messages';
import type { MemoryChoice, MemorySync, SyncCommand } from './memorySync';
import { checkedTeamStatus, teamCommand, type TeamBinding, type TeamRequest, type TeamStatus } from './memoryTeam';
import type { Server } from './servers';
import type { AggSession, ConfigDirInfo } from './types';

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
  estimated_usd: number;
  cost_per_million_usd: number;
  profile: string;
  consent_id: string;
  first_prompt_supported?: boolean;
  first_prompt?: boolean;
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

export function memorySemanticCost(status: MemorySemantic) {
  const format = new Intl.NumberFormat(intlLocale(), { maximumFractionDigits: 6 });
  const dollars = (value: number) => format.format(Math.ceil(value * 1e6) / 1e6);
  const rate = dollars(status.cost_per_million_usd);
  return status.available && status.state === 'off'
    ? m.memory_semantic_price({estimate: dollars(status.estimated_usd), rate})
    : m.memory_semantic_rate({rate});
}

export interface MemoryScope { session: string; lifecycle_id: string }
export interface MemoryPreview { digest: string; entries: Pick<MemoryNote, 'id' | 'title' | 'body'>[] }
type Session = Pick<AggSession, 'serverId' | 'name' | 'lifecycle_id' | 'shared' | 'outside' | 'serverInvite'> &
  {transfer_id?: string | null; transfer_phase?: string | null};

export function memoryScope(server: Pick<Server, 'id' | 'invite' | 'disabled' | 'removed' | 'ephemeral'>, row: Session): MemoryScope | null {
  if (server.invite || server.disabled || server.removed || server.ephemeral || row.serverId !== server.id
      || row.serverInvite || row.outside || row.shared || !row.lifecycle_id?.trim() || !row.name.trim()
      || (row.transfer_id && row.transfer_phase !== 'complete')) return null;
  return { session: row.name, lifecycle_id: row.lifecycle_id };
}

export function memoryCorrection(note: MemoryNote | null, title: string, body: string) {
  if (!note) return {title, body};
  const {id, revision: expected_revision, pinned, kind, validity, evidence} = note;
  return {title, body, id, expected_revision, pinned, kind, validity, evidence};
}

export function sameSummaryMode(a: SummaryMode, b: SummaryMode) {
  if (typeof a === 'string' || typeof b === 'string') return a === b;
  if ('harness' in a) return 'harness' in b && a.harness.provider === b.harness.provider;
  return 'account' in b && a.account.provider === b.account.provider && a.account.account === b.account.account;
}

export function memorySummaryChoices(config: Pick<MemoryConfig, 'api_available' | 'api_id' | 'api_label'
  | 'dream_api_available' | 'openrouter_available' | 'claude_harness_available' | 'codex_harness_available'>,
  claude: Pick<ConfigDirInfo, 'label' | 'path'>[], codex: Pick<CodexAccount, 'id'>[]) {
  const result: {label: string; mode: SummaryMode; api_id?: string}[] = [
    { label: m.memory_beta_manual(), mode: 'manual' },
    { label: m.memory_beta_session(), mode: 'session' },
  ];
  if (config.api_available && config.api_id && config.api_label?.trim()) {
    result.push({ label: `${m.memory_beta_api()} · ${config.api_label}`, mode: 'api', api_id: config.api_id });
  }
  // Servidor antigo não informa estes modos e não os aceita.
  if (config.dream_api_available === true) result.push({ label: m.memory_beta_dream_api(), mode: 'dream_api' });
  if (config.openrouter_available === true) result.push({ label: m.memory_beta_openrouter(), mode: 'openrouter' });
  if (config.claude_harness_available === true) {
    result.push({ label: m.memory_beta_harness_claude(), mode: {harness: {provider: 'claude'}} });
  }
  if (config.codex_harness_available === true) {
    result.push({ label: m.memory_beta_harness_codex(), mode: {harness: {provider: 'codex'}} });
  }
  for (const {path, label} of claude) {
    const account = claudeAccountFolder(path);
    if (account) result.push({ label: `Claude · ${label}`, mode: {account: {provider: 'claude', account}} });
  }
  for (const {id} of codex) {
    result.push({ label: `Codex · ${id}`, mode: {account: {provider: 'codex', account: id}} });
  }
  return result;
}

export function memoryMetadata(note: MemoryNote | MemoryChoice) {
  const kind = {note: m.memory_beta_note, decision: m.memory_beta_decision, solution: m.memory_beta_solution, summary: m.memory_beta_summary_kind, inbox: m.memory_beta_inbox};
  const validity = {current: m.memory_beta_current, superseded: m.memory_beta_superseded, invalid: m.memory_beta_invalid, conflicted: m.memory_beta_conflicted};
  return [note.pinned && m.memory_beta_star(), kind[note.kind](), validity[note.validity](),
    'revision' in note ? m.memory_beta_revision({revision: note.revision, date: note.updated_at.slice(0, 10)})
      : [note.updated_at, note.hash.slice(0, 8), note.evidence ? m.memory_beta_source({source:note.evidence}) : m.memory_beta_missing_source()].join(' · ')].filter(Boolean).join(' · ');
}

const configPath = '/api/memory/config';

export async function memorySettings(server: Server, patch?: {enabled:boolean; summary?:SummaryMode; api_id?:string}): Promise<MemoryConfig> {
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
    semantic: (enabled:boolean, status:Pick<MemorySemantic, 'consent_id' | 'first_prompt_supported'>, firstPrompt = false) =>
      post<{semantic:MemorySemantic}>('semantic', {
        enabled, consent_id:status.consent_id,
        first_prompt:enabled && status.first_prompt_supported === true && firstPrompt ? true : undefined,
      }),
    semanticStatus: () => post<{semantic:MemorySemantic}>('semantic_status'),
    team: async (request:TeamRequest, binding:TeamBinding | null) =>
      checkedTeamStatus(await post<TeamStatus>('team', {command:teamCommand(request,binding)}, 90_000)),
    read: (id:string) => post<{note:MemoryNote}>('read',{id}),
    history: (id:string) => post<{notes:MemoryNote[]}>('history',{id}),
    save: (note:ReturnType<typeof memoryCorrection>) => post<{note:MemoryNote}>('save',{note}),
    forget: (note:MemoryNote) => post<{deleted:true}>('forget',{id:note.id,expected_revision:note.revision,confirm:true}),
    pause: (paused:boolean) => post<{paused:boolean; semantic?:MemorySemantic}>('pause',{paused}),
    preview: (markdown:string) => post<MemoryPreview>('preview',{markdown}),
    import: (markdown:string,digest:string,selected:string[]) => post<{batch:string; imported:number}>('import',{markdown,digest,selected}),
    undo: (batch:string) => post<{undone:true}>('undo_import',{batch}),
    export: () => post<{markdown:string}>('export'),
  };
}
