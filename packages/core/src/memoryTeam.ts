import { apiFetchForServer } from './api';
import * as m from './paraglide/messages';
import type { MemoryNote } from './privateMemory';
import type { Server } from './servers';

export type TeamRole = 'admin' | 'reader' | 'publisher';
export type TeamAccount = { account: string; role: TeamRole };
export type DecisionContent = { title: string; body: string; rationale: string; applies_to: string };
export type TeamDraft = DecisionContent & { id: string | null; expected_revision: number };
export type TeamDecision = DecisionContent & {
  id: string;
  revision: number;
  sequence: number;
  can_revise: boolean;
  author: string;
  editor: string;
  updated_at: string;
};
export type TeamBinding = { name: string; org: string; project: string; hosted: boolean; card: string };
export interface TeamRegistry extends TeamAccount {
  name: string;
  org: string;
  project: string;
  sequence: number;
  audience: TeamAccount[];
  decisions: TeamDecision[];
  preview: { draft: TeamDraft; token: string } | null;
  next_before: number | null;
}
export interface TeamStatus {
  online: boolean;
  organizations: {slug: string; name: string}[];
  members: string[];
  membership_tags: Record<string,string>;
  binding: TeamBinding | null;
  draft: TeamDraft | null;
  registry: TeamRegistry | null;
}
export type TeamRequest =
  | {op: 'status' | 'leave' | 'recover'}
  | {op: 'create'; org: string; name: string}
  | {op: 'join'; card: string}
  | {op: 'draft'; draft: TeamDraft | null}
  | {op: 'search'; query: string; before?: number}
  | {op: 'grant'; account: string; membership_tag:string; role: Exclude<TeamRole, 'admin'> | null}
  | {op: 'preview'; draft: TeamDraft}
  | {op: 'publish'; draft: TeamDraft; token: string}
  | {op: 'withdraw'; id: string; expected_revision: number};

export function teamCommand(request: TeamRequest, binding: TeamBinding | null) {
  if (request.op === 'status' || request.op === 'create' || request.op === 'join') return request;
  if (!binding && request.op !== 'draft')
    throw Object.assign(new Error('memory_scope_changed'), {code:'memory_scope_changed'});
  return { ...request, project: binding?.project ?? null };
}

export function checkedTeamStatus(status: TeamStatus): TeamStatus {
  const { binding, registry } = status;
  if (registry && (!binding || binding.project !== registry.project || binding.org !== registry.org || binding.name !== registry.name))
    throw Object.assign(new Error('memory_scope_changed'), {code:'memory_scope_changed'});
  return status.online ? status : expireTeam(status);
}

export function expireTeam(status: TeamStatus): TeamStatus {
  return { ...status, online:false, registry:null, members:[], membership_tags:{}, organizations:[] };
}

export function teamDraft(note?: Pick<MemoryNote, 'title' | 'body'> | null): TeamDraft {
  return {title:note?.title ?? '', body:note?.body ?? '', rationale:'', applies_to:'', id:null, expected_revision:0};
}

/** O servidor recusa publicar sem título, decisão e justificativa. */
export function draftReady(draft: Pick<TeamDraft, 'title' | 'body' | 'rationale'>): boolean {
  return !!(draft.title.trim() && draft.body.trim() && draft.rationale.trim());
}

/** Texto do erro de uma ação da equipe, pelo código do servidor. */
export function teamFailure(error: unknown): string {
  const { code, status } = (error as { code?: string; status?: number } | null) ?? {};
  if (code === 'memory_invalid') return m.memory_team_invalid();
  if (code === 'memory_conflict' || code === 'memory_scope_changed' || status === 409) return m.memory_team_conflict();
  if (code === 'memory_unknown_project' || status === 401 || status === 403) return m.memory_team_denied();
  return m.memory_team_failure();
}

export function reviseDecision(item: TeamDecision): TeamDraft {
  const { id, revision:expected_revision, title, body, rationale, applies_to } = item;
  return { id, expected_revision, title, body, rationale, applies_to };
}

export function teamRole(role: TeamRole | null) {
  return role === 'admin' ? m.memory_team_admin() : role === 'publisher' ? m.memory_team_publisher()
    : role === 'reader' ? m.memory_team_reader() : m.memory_team_none();
}

export function teamAccount({account, role}: TeamAccount) {
  return m.memory_team_role({account, role:teamRole(role)});
}

export function decisionRevision(item: TeamDecision) {
  return m.memory_team_revision({revision:item.revision, date:item.updated_at.slice(0,10), author:item.author, editor:item.editor});
}

export function verifiedRevision(registry: TeamRegistry | null, request: Pick<TeamDecision, 'id' | 'revision'>) {
  const item = registry?.decisions.find(d => d.id === request.id && d.revision === request.revision);
  return item?.can_revise ? reviseDecision(item) : undefined;
}

export function mayKeepRevision(draft: TeamDraft, previous: TeamRegistry | null, current: TeamRegistry | null, preview: boolean) {
  if (!previous || !current || previous.project !== current.project || previous.org !== current.org
    || previous.account !== current.account || current.role === 'reader') return false;
  const item = current.decisions.find(decision => decision.id === draft.id);
  if (item) return item.can_revise && item.revision === draft.expected_revision;
  // A resposta de prévia pode trazer só a primeira página do registro.
  const checked = current.preview?.draft;
  return !!(preview && checked && checked.id === draft.id && checked.expected_revision === draft.expected_revision);
}

/** Rascunho guardado de um projeto; `source` = agente que escreveu a nota, `null` = o dono preparou. */
export interface TeamDraftEntry { project: string; label: string; binding: TeamBinding | null; draft: TeamDraft; source: string | null }
export interface TeamPublished {
  project: string;
  label: string;
  org: string;
  org_name: string;
  name: string;
  /** `false` = o vínculo não respondeu a tempo; `decisions` vem vazio. */
  online: boolean;
  decisions: TeamDecision[];
  next_before: number | null;
}

/**
 * Vínculo para agir numa decisão publicada: a lista não traz o projeto do cartão, então vem da consulta de status,
 * e só vale se ainda é a equipe que a lista mostrou.
 */
export function publishedBinding(item: Pick<TeamPublished, 'org' | 'name'>, status: Pick<TeamStatus, 'binding'>): TeamBinding | null {
  const { binding } = status;
  return binding && binding.org === item.org && binding.name === item.name ? binding : null;
}

/** Equipe pela página do dono, por id local do projeto e sem sessão. Só o aparelho do dono. */
export function memoryTeamOwner(server: Server) {
  const post = <T>(body: object) =>
    apiFetchForServer<T>(server, '/api/memory/team', { method: 'POST', body: JSON.stringify(body) }, 90_000);
  return {
    run: async (project: string, request: TeamRequest, binding: TeamBinding | null) =>
      checkedTeamStatus(await post<TeamStatus>({ project, command: teamCommand(request, binding) })),
    drafts: () => post<{ drafts: TeamDraftEntry[]; unreadable: string[] }>({ command: 'drafts' }),
    /** `before`: página seguinte de cada vínculo, pelo id local do projeto. */
    published: (query = '', before: Record<string, number> = {}) =>
      post<{ items: TeamPublished[] }>({ command: { op: 'published', query, before } }),
  };
}
