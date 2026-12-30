// Empresa no Hangar Connect: perfil, empresas, convites de entrada e caixa efêmera de convites de sessão.
import { apiFetchForServer } from './api';
import type { Server } from './servers';
import { keepingInvite } from './share';

export type OrgRole = 'admin' | 'member';
export type OrgInviteKind = 'share' | 'pair';
export type OrgPairLevel = 'view' | 'full';

export interface OrgProfile {
  account: string;
  display_name: string | null;
  // 0 = sem miniatura; a versão só cresce: é a chave da foto guardada. avatar_version ausente = o
  // Connect não aceita foto (enviar falharia ou apagaria o nome); para exibir, vale 0.
  avatar_url?: string | null;
  avatar_version?: number;
}

/** O Connect do perfil aceita foto: só então a tela oferece enviar e remover. */
export function orgPhotoSupported(profile: Pick<OrgProfile, 'avatar_version'>): boolean {
  return typeof profile.avatar_version === 'number';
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
  avatar_url?: string | null;
  avatar_version?: number;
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
  from_avatar_url?: string | null;
  from_avatar_version?: number;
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

export const ORG_AVATAR_TYPES = ['image/png', 'image/jpeg', 'image/webp'] as const;
export type OrgAvatarType = (typeof ORG_AVATAR_TYPES)[number];
/** Lado da miniatura que o app envia; o Connect guarda até 128 KiB. */
export const ORG_AVATAR_SIDE = 128;
export const ORG_AVATAR_MAX_BYTES = 128 * 1024;

export interface OrgAvatar {
  content_type: string;
  data_base64: string;
}

/** Envia a miniatura já reduzida pelo app. 413 = grande demais; 422 = tipo não confere. */
export function uploadOrgAvatar(
  server: Server,
  contentType: OrgAvatarType,
  dataBase64: string,
): Promise<{ account: string; avatar_version: number }> {
  return apiFetchForServer<{ account: string; avatar_version: number }>(
    server,
    '/api/orgs/profile/avatar',
    { method: 'PUT', body: JSON.stringify({ content_type: contentType, data_base64: dataBase64 }) },
    30_000,
  );
}

export function deleteOrgAvatar(server: Server): Promise<{ ok: true }> {
  return apiFetchForServer<{ ok: true }>(server, '/api/orgs/profile/avatar', { method: 'DELETE' }, WAIT);
}

/** Miniatura de um membro; 404 = sem miniatura, 403 = fora da empresa. */
export function getOrgMemberAvatar(server: Server, slug: string, account: string): Promise<OrgAvatar> {
  return apiFetchForServer<OrgAvatar>(server, `/api/orgs/${enc(slug)}/members/${enc(account)}/avatar`, undefined, WAIT);
}

export type OrgPhotoSource = { kind: 'thumbnail'; slug: string } | { kind: 'url'; url: string };

/** As fontes da foto na ordem em que valem: a miniatura (versão acima de 0 e uma empresa para a rota), depois o
 *  endereço https. Vazio = iniciais. A mesma regra do nativo (`photo_sources`). */
export function orgPhotoSources(
  slug: string | null | undefined,
  avatarUrl: string | null | undefined,
  avatarVersion: number | null | undefined,
): OrgPhotoSource[] {
  const out: OrgPhotoSource[] = [];
  if ((avatarVersion ?? 0) > 0 && slug) out.push({ kind: 'thumbnail', slug });
  const url = avatarUrl?.trim();
  // Só https: o endereço vem de terceiro e é pedido sem a credencial do servidor.
  if (url && /^https:\/\/[^/\s]+/i.test(url)) out.push({ kind: 'url', url });
  return out;
}

/** Chave da foto guardada: a conta com a versão da miniatura, qualquer que seja a empresa, ou com o endereço. */
export function orgPhotoKey(account: string, source: OrgPhotoSource, avatarVersion: number | null | undefined): string {
  return source.kind === 'thumbnail' ? `${account}\0v${avatarVersion ?? 0}` : `${account}\0u${source.url}`;
}

/** Data URI da miniatura; null fora de PNG, JPEG e WebP. */
export function orgAvatarDataUri(avatar: OrgAvatar): string | null {
  const type = avatar.content_type.toLowerCase();
  if (!(ORG_AVATAR_TYPES as readonly string[]).includes(type) || !avatar.data_base64) return null;
  return `data:${type};base64,${avatar.data_base64}`;
}

// `value` existe para a tela nascer com a foto, sem esperar a promessa.
interface Thumbnail { promise: Promise<string | null>; value?: string; until: number }

const thumbnails = new Map<string, Thumbnail>();
// Por servidor: cada um fala com o próprio Connect, onde a mesma conta e versão podem ser outra foto.
const thumbnailKey = (server: Server, account: string, avatarVersion: number) =>
  `${server.id}\0${orgPhotoKey(account, { kind: 'thumbnail', slug: '' }, avatarVersion)}`;

/** A miniatura como data URI, buscada uma vez por servidor, conta e versão; null quando não veio (a tela segue para o
 *  endereço ou as iniciais). A falha é lembrada por `ORG_MEMBERS_RETRY_MS`. */
export function orgThumbnailUri(
  server: Server,
  slug: string,
  account: string,
  avatarVersion: number,
  fetchAvatar: typeof getOrgMemberAvatar = getOrgMemberAvatar,
  now: () => number = Date.now,
): Promise<string | null> {
  const key = thumbnailKey(server, account, avatarVersion);
  const known = thumbnails.get(key);
  if (known && now() < known.until) return known.promise;
  const entry: Thumbnail = { promise: Promise.resolve(null), until: Infinity };
  entry.promise = fetchAvatar(server, slug, account).then(
    (avatar) => {
      const uri = orgAvatarDataUri(avatar);
      if (uri === null) console.warn('org thumbnail: unsupported content type', avatar.content_type);
      return uri;
    },
    (cause: unknown) => {
      const { status, code } = (cause ?? {}) as { status?: unknown; code?: unknown };
      console.warn('org thumbnail: fetch failed', status, code);
      return null;
    },
  ).then((uri) => {
    if (uri !== null) entry.value = uri;
    // Sem esperar, cada foto montada refaria o pedido (um 403 que não muda, por exemplo).
    else if (thumbnails.get(key) === entry) entry.until = now() + ORG_MEMBERS_RETRY_MS;
    return uri;
  });
  thumbnails.set(key, entry);
  return entry.promise;
}

/** A miniatura já buscada, sem esperar; null enquanto não chegou. */
export function orgThumbnailKnown(server: Server, account: string, avatarVersion: number): string | null {
  return thumbnails.get(thumbnailKey(server, account, avatarVersion))?.value ?? null;
}

/** Quanto a lista de membros vale: foto trocada por um colega aparece no selo sem abrir a Empresa. */
export const ORG_MEMBERS_TTL_MS = 5 * 60_000;
/** Quanto uma busca que falhou (lista de membros ou miniatura) é lembrada: cada cabeçalho ou foto montada não espera
 *  outro prazo de rede. */
export const ORG_MEMBERS_RETRY_MS = 60_000;

/** `value` é a última lista lida, mesmo vencida; `until` é quando a busca seguinte vai à rede (Infinity em voo). */
interface MemberList { promise: Promise<OrgMember[] | null>; value?: OrgMember[]; until: number }

const memberLists = new Map<string, MemberList>();
const membersKey = (server: Server, slug: string) => `${server.id}\0${slug}`;
const memberListeners = new Map<string, Set<(members: OrgMember[]) => void>>();

function publishMembers(key: string, members: OrgMember[]): void {
  for (const listener of memberListeners.get(key) ?? []) listener(members);
}

/** Avisa cada lista nova de `slug` lida por `server`: a tela já montada (a conversa sob a Empresa no tablet) relê. */
export function subscribeOrgMembers(server: Server, slug: string, listener: (members: OrgMember[]) => void): () => void {
  const key = membersKey(server, slug);
  const set = memberListeners.get(key) ?? new Set();
  set.add(listener);
  memberListeners.set(key, set);
  return () => {
    set.delete(listener);
    if (set.size === 0 && memberListeners.get(key) === set) memberListeners.delete(key);
  };
}

/** Membros de `slug` lidos por `server`: uma busca por empresa enquanto vale; a falha devolve a última lista lida,
 *  ou null sem nenhuma (a foto vira iniciais). A tela Empresa renova com `rememberOrgMembers`. */
export function orgMembersCached(
  server: Server,
  slug: string,
  fetchMembers: typeof listOrgMembers = listOrgMembers,
  now: () => number = Date.now,
): Promise<OrgMember[] | null> {
  const key = membersKey(server, slug);
  const known = memberLists.get(key);
  if (known && now() < known.until) return known.promise;
  const entry: MemberList = { promise: Promise.resolve(null), value: known?.value, until: Infinity };
  // A lista gravada pela tela Empresa durante a busca vence o resultado dela, também para quem espera esta busca.
  entry.promise = fetchMembers(server, slug).then(
    (res) => {
      const current = memberLists.get(key);
      if (current !== entry) return current?.value ?? res.members;
      entry.value = res.members;
      entry.until = now() + ORG_MEMBERS_TTL_MS;
      publishMembers(key, res.members);
      return res.members;
    },
    () => {
      const current = memberLists.get(key);
      if (current !== entry) return current?.value ?? entry.value ?? null;
      entry.until = now() + ORG_MEMBERS_RETRY_MS;
      return entry.value ?? null;
    },
  );
  memberLists.set(key, entry);
  return entry.promise;
}

/** A última lista lida, sem esperar, mesmo vencida; null enquanto nenhuma chegou. A atual vem de `orgMembersCached`. */
export function orgMembersKnown(server: Server, slug: string): OrgMember[] | null {
  return memberLists.get(membersKey(server, slug))?.value ?? null;
}

/** Guarda a lista que a tela Empresa acabou de ler: foto nova aparece no cabeçalho sem outra busca. */
export function rememberOrgMembers(server: Server, slug: string, members: OrgMember[], now: () => number = Date.now): void {
  const key = membersKey(server, slug);
  memberLists.set(key, { promise: Promise.resolve(members), value: members, until: now() + ORG_MEMBERS_TTL_MS });
  publishMembers(key, members);
}

/** Só para testes: esquece as miniaturas, as listas de membros guardadas e quem as acompanha. */
export function forgetOrgCaches(): void {
  thumbnails.clear();
  memberLists.clear();
  memberListeners.clear();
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
  return keepingInvite(apiFetchForServer(
    server,
    `/api/orgs/invites/${enc(id)}/accept-pair`,
    { method: 'POST', body: JSON.stringify(body) },
    // Até 3 min conferindo se o endereço desta máquina abre pela internet, mais a sessão nova e o resgate. O iOS mata
    // o fetch em segundo plano, e essa queda não é do servidor (o mesmo do `postFunnel`).
    290_000, true, undefined, false,
  ));
}
