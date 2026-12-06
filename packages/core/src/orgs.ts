// Empresa no Hangar Connect: perfil, empresas, convites de entrada e caixa efêmera de convites de sessão.
import { apiFetchForServer } from './api';
import type { Server } from './servers';

export type OrgRole = 'admin' | 'member';
export type OrgInviteKind = 'share' | 'pair';
export type OrgPairLevel = 'view' | 'full';

export interface OrgProfile {
  account: string;
  display_name: string | null;
}

export interface OrgSummary {
  slug: string;
  name: string;
  role: OrgRole;
  member_count: number;
  online_count: number;
}

export interface OrgInfo {
  slug: string;
  name: string;
  role: OrgRole;
}

export interface OrgMember {
  account: string;
  display_name: string | null;
  role: OrgRole;
  online: boolean;
}

export interface OrgMembersResponse {
  org: OrgInfo;
  members: OrgMember[];
}

export interface OrgJoinInvite {
  id: string;
  code: string;
  url: string;
  created_by: string | null;
  uses: number;
  max_uses: number;
  expires_at: number;
}

export interface OrgSessionInvite {
  id: string;
  org_slug: string;
  org_name: string;
  from_account: string;
  from_display_name: string | null;
  to_account: string;
  to_display_name: string | null;
  kind: OrgInviteKind;
  session_name: string;
  level: OrgPairLevel | null;
  note: string | null;
  created_at: number;
  expires_at: number;
}

export interface OrgSessionInvitesResponse {
  received: OrgSessionInvite[];
  sent: OrgSessionInvite[];
}

export interface OrgSessionInviteLink {
  id: string;
  org_slug: string;
  kind: OrgInviteKind;
  link: string;
  from_account: string;
  from_display_name: string | null;
  session_name: string;
  level: OrgPairLevel | null;
}

export interface CreatedOrgSessionInvite {
  id: string;
  expires_at: number;
}

const WAIT = 15_000;
const enc = encodeURIComponent;

/** Normaliza código cru (`ORG-...`) ou deep-link (`hangar://org/ORG-...`). */
export function normalizeOrgJoinCode(raw: string): string {
  const trimmed = raw.trim();
  return trimmed.replace(/^hangar:\/\/org\//i, '').replace(/\/+$/, '').toUpperCase();
}

export function getOrgProfile(server: Server): Promise<OrgProfile> {
  return apiFetchForServer<OrgProfile>(server, '/api/orgs/profile', undefined, WAIT);
}

export function updateOrgProfile(server: Server, displayName: string | null): Promise<OrgProfile> {
  return apiFetchForServer<OrgProfile>(
    server,
    '/api/orgs/profile',
    { method: 'PUT', body: JSON.stringify({ display_name: displayName }) },
    WAIT,
  );
}

export function listOrgs(server: Server): Promise<{ orgs: OrgSummary[] }> {
  return apiFetchForServer<{ orgs: OrgSummary[] }>(server, '/api/orgs', undefined, WAIT);
}

export function createOrg(server: Server, slug: string, name: string): Promise<OrgInfo> {
  return apiFetchForServer<OrgInfo>(
    server,
    '/api/orgs',
    { method: 'POST', body: JSON.stringify({ slug, name }) },
    WAIT,
  );
}

export function joinOrg(server: Server, code: string): Promise<OrgInfo> {
  return apiFetchForServer<OrgInfo>(
    server,
    '/api/orgs/join',
    { method: 'POST', body: JSON.stringify({ code: normalizeOrgJoinCode(code) }) },
    WAIT,
  );
}

export function listOrgMembers(server: Server, slug: string): Promise<OrgMembersResponse> {
  return apiFetchForServer<OrgMembersResponse>(server, `/api/orgs/${enc(slug)}/members`, undefined, WAIT);
}

export function updateOrgMemberRole(server: Server, slug: string, account: string, role: OrgRole): Promise<{ ok: true }> {
  return apiFetchForServer<{ ok: true }>(
    server,
    `/api/orgs/${enc(slug)}/members/${enc(account)}`,
    { method: 'PATCH', body: JSON.stringify({ role }) },
    WAIT,
  );
}

export function removeOrgMember(server: Server, slug: string, account: string): Promise<{ ok: true }> {
  return apiFetchForServer<{ ok: true }>(
    server,
    `/api/orgs/${enc(slug)}/members/${enc(account)}`,
    { method: 'DELETE' },
    WAIT,
  );
}

export function listOrgJoinInvites(server: Server, slug: string): Promise<{ invites: OrgJoinInvite[] }> {
  return apiFetchForServer<{ invites: OrgJoinInvite[] }>(server, `/api/orgs/${enc(slug)}/join-invites`, undefined, WAIT);
}

export function createOrgJoinInvite(
  server: Server,
  slug: string,
  opts: { max_uses?: number; ttl_days?: number } = {},
): Promise<OrgJoinInvite> {
  return apiFetchForServer<OrgJoinInvite>(
    server,
    `/api/orgs/${enc(slug)}/join-invites`,
    { method: 'POST', body: JSON.stringify(opts) },
    WAIT,
  );
}

export function revokeOrgJoinInvite(server: Server, slug: string, id: string): Promise<{ ok: true }> {
  return apiFetchForServer<{ ok: true }>(
    server,
    `/api/orgs/${enc(slug)}/join-invites/${enc(id)}`,
    { method: 'DELETE' },
    WAIT,
  );
}

export function sendOrgShareInvite(
  server: Server,
  sessionName: string,
  body: { org: string; to_account: string; note?: string },
): Promise<CreatedOrgSessionInvite> {
  return apiFetchForServer<CreatedOrgSessionInvite>(
    server,
    `/api/sessions/${enc(sessionName)}/org-share`,
    { method: 'POST', body: JSON.stringify(body) },
    240_000,
  );
}

export function sendOrgPairInvite(
  server: Server,
  sessionName: string,
  body: { org: string; to_account: string; level: OrgPairLevel; note?: string },
): Promise<CreatedOrgSessionInvite> {
  return apiFetchForServer<CreatedOrgSessionInvite>(
    server,
    `/api/sessions/${enc(sessionName)}/org-pair`,
    { method: 'POST', body: JSON.stringify(body) },
    240_000,
  );
}

export function listOrgSessionInvites(server: Server): Promise<OrgSessionInvitesResponse> {
  return apiFetchForServer<OrgSessionInvitesResponse>(server, '/api/orgs/invites', undefined, WAIT);
}

export function getOrgSessionInviteLink(server: Server, id: string): Promise<OrgSessionInviteLink> {
  return apiFetchForServer<OrgSessionInviteLink>(server, `/api/orgs/invites/${enc(id)}/link`, undefined, WAIT);
}

export function completeOrgSessionInvite(server: Server, id: string): Promise<{ ok: true }> {
  return apiFetchForServer<{ ok: true }>(server, `/api/orgs/invites/${enc(id)}/complete`, { method: 'POST' }, WAIT);
}

export function declineOrgSessionInvite(server: Server, id: string): Promise<{ ok: true }> {
  return apiFetchForServer<{ ok: true }>(server, `/api/orgs/invites/${enc(id)}/decline`, { method: 'POST' }, WAIT);
}

export function revokeLocalOrgSessionInvite(
  server: Server,
  id: string,
): Promise<{ found: boolean; revoked: boolean }> {
  return apiFetchForServer<{ found: boolean; revoked: boolean }>(
    server,
    `/api/orgs/invites/${enc(id)}/revoke-local`,
    { method: 'POST' },
    5_000,
  );
}

export function cancelOrgSessionInvite(server: Server, id: string): Promise<{ ok: true; local_revoked?: boolean }> {
  return apiFetchForServer<{ ok: true; local_revoked?: boolean }>(
    server,
    `/api/orgs/invites/${enc(id)}`,
    { method: 'DELETE' },
    WAIT,
  );
}

export function acceptOrgPairInvite(
  server: Server,
  id: string,
  body: { session?: string; new_session?: Record<string, unknown>; level: OrgPairLevel },
): Promise<{
  ok: true;
  alias: string;
  owner: string;
  session: string;
  level: OrgPairLevel;
  level_given: OrgPairLevel;
  complete_pending?: boolean;
  complete_error?: string;
}> {
  return apiFetchForServer(
    server,
    `/api/orgs/invites/${enc(id)}/accept-pair`,
    { method: 'POST', body: JSON.stringify(body) },
    90_000,
  );
}
