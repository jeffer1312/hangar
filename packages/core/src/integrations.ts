// Integrações MCP externas (`/api/integrations/*`) e aprovações SSE (`integrations_approvals`).
// Segredos viajam somente na escrita (POST/PATCH) e nunca retornam em listagens.
import { integrationsFetchForServer } from './api';
import { isMissingRoute } from './pluginUi';
import type { LanInfo, Server } from './servers';
import * as m from './paraglide/messages';
import { providerName, relativeTime } from './format';
import { fold } from './accountsList';
import type { SessionInfo } from './types';

// `oauth_dcr_or_bearer` só chega de servidor anterior ao preset por token.
// `oauth_hangar_app`: login pelo app público do Hangar no provedor, sem Client ID nem segredo na tela.
export type PresetAuthKind = 'none' | 'bearer' | 'oauth_dcr' | 'oauth_manual_client' | 'oauth_dcr_or_bearer' | 'oauth_hangar_app';

export interface IntegrationSetupGuide {
  title: string;
  steps: string[];
  docs_hint?: string | null;
  /** Página do provedor onde a configuração começa. */
  docs_url?: string | null;
  /** Endereço de retorno do OAuth nesta máquina, pronto para copiar. */
  redirect_uri?: string | null;
  /** Vídeo curto da configuração, aberto no navegador do sistema. */
  video_url?: string | null;
  video_minutes?: number | null;
}

/** Marca do serviço que o servidor manda: logo embutido nos clientes (`icon`) e a cor dele (`#RRGGBB`). */
export interface IntegrationBrand {
  icon: string;
  color: string;
}

export interface IntegrationPreset {
  id: string;
  name: string;
  category: string;
  description: string;
  url: string;
  url_editable: boolean;
  auth_kind: PresetAuthKind;
  default_scopes: string[];
  requires_loopback_redirect: boolean;
  setup_guide?: IntegrationSetupGuide | null;
  brand?: IntegrationBrand | null;
  /** Login pelo app do Hangar: o serviço nativo que a integração criada usa. */
  hangar_app?: { service: string } | null;
  /** Fora da lista de adicionar; vem só para editar a integração já criada com ele. */
  hidden?: boolean;
  /** Família mostrada num cartão só (ex.: `google`). */
  group?: string | null;
  /** Nome do serviço dentro do cartão da família. */
  short_name?: string | null;
}

export type IntegrationTransport =
  | { kind: 'remote_http'; url: string; header_names: string[] }
  | { kind: 'local_stdio'; command: string[]; cwd?: string | null; env_keys: string[] }
  | { kind: 'builtin'; service: string };

export type IntegrationTransportInput =
  | { kind: 'remote_http'; url: string; header_names?: string[] }
  | { kind: 'local_stdio'; command: string[]; cwd?: string | null; env_keys?: string[] }
  | { kind: 'builtin'; service: string };

export type IntegrationAuthConfig =
  | { kind: 'none' }
  | { kind: 'bearer' }
  | { kind: 'oauth_dcr' }
  | { kind: 'oauth_manual_client'; client_id: string; scopes: string[] }
  | { kind: 'oauth_hangar_app' };

export type PermissionPolicy = 'read_free_ask_write' | 'allow_all' | 'read_only';
export type IntegrationStatus = 'ready' | 'auth_required' | 'auth_expired' | 'disabled' | 'error';
export type ToolAccess = 'read' | 'allowed_always' | 'ask_write' | 'blocked';

export interface IntegrationView {
  id: string;
  name: string;
  preset?: string | null;
  enabled: boolean;
  transport: IntegrationTransport;
  auth: IntegrationAuthConfig;
  policy: PermissionPolicy;
  pinned: boolean;
  projects: string[];
  allowed_tools: string[];
  created_at: number;
  updated_at: number;
  status: IntegrationStatus;
  last_error?: string;
  brand?: IntegrationBrand | null;
  can_reuse_google_credentials?: boolean;
  /** Time e usuário da conta conectada pelo app do Hangar, sem segredo; `null` antes do login. */
  account_label?: string | null;
  /** Repasse às outras máquinas do dono; ausente em servidor anterior a ele, que vale como `all`. */
  share?: IntegrationShare;
  /** Cópias com o mesmo login em outras máquinas; `login_members` traz os `server_id` (esta inclusa). */
  login_group?: string | null;
  login_members?: string[];
  /** O último resultado da cópia para cada máquina; omitido quando não há. */
  copies?: IntegrationCopyRecord[];
}

export interface IntegrationShare {
  mode: 'all' | 'none' | 'only';
  machines: string[];
}

export type IntegrationCopyStatus = 'copied' | 'queued' | 'old_version' | 'conflict' | 'local_only' | 'preset_unavailable' | 'failed';

export interface IntegrationCopyResult {
  server_id: string;
  status: IntegrationCopyStatus;
  message?: string;
}

export interface IntegrationCopyRecord extends IntegrationCopyResult {
  at: string;
}

/** Integração que outra máquina repassa a esta (C7), sem segredo. */
export interface RemoteIntegration {
  id: string;
  name: string;
  preset?: string | null;
  brand?: IntegrationBrand | null;
  status: IntegrationStatus;
  policy: PermissionPolicy;
  account_label?: string | null;
  login_group?: string | null;
  project_bound?: boolean;
  /** "Usar daqui" desligado nesta máquina. */
  hidden_here: boolean;
}

/** Outra máquina do dono; desligada, vem do que a última volta viu. `name` é o apelido do `peers.json`. */
export interface RemoteMachine {
  server_id: string;
  name: string;
  online: boolean;
  last_seen: string | null;
  outdated: boolean;
  integrations: RemoteIntegration[];
}

export interface IntegrationToolSummary {
  name: string;
  description?: string | null;
  input_schema: unknown;
  read_only_hint?: boolean | null;
  effective_access: ToolAccess;
}

export interface IntegrationSecretsPatch {
  bearer_token?: string | null;
  headers?: Record<string, string | null> | null;
  oauth_client_secret?: string | null;
  client_secret?: string | null;
  env?: Record<string, string | null> | null;
}

export interface CreateIntegrationInput {
  id: string;
  name: string;
  preset?: string | null;
  enabled?: boolean;
  transport: IntegrationTransportInput;
  auth: IntegrationAuthConfig;
  policy?: PermissionPolicy;
  pinned?: boolean;
  projects?: string[];
  allowed_tools?: string[];
  secrets?: IntegrationSecretsPatch;
  reuse_google_credentials_from?: string;
}

export interface UpdateIntegrationInput {
  name?: string;
  preset?: string | null;
  enabled?: boolean;
  transport?: IntegrationTransportInput;
  auth?: IntegrationAuthConfig;
  policy?: PermissionPolicy;
  pinned?: boolean;
  projects?: string[];
  allowed_tools?: string[];
  add_allowed_tools?: string[];
  remove_allowed_tools?: string[];
  secrets?: IntegrationSecretsPatch | null;
  share?: IntegrationShare;
}

export type OAuthOrigin = 'desktop' | 'mobile';

export interface OAuthStartInput {
  origin_client: OAuthOrigin;
  public_base_url?: string;
  cimd_client_id_url?: string;
}

export interface OAuthStartResult {
  mode: 'open_url' | 'handoff_desktop';
  authorize_url: string;
  redirect_uri: string;
  reason?: string;
}

export type TestIntegrationResult =
  | { status: 'ready'; tools: IntegrationToolSummary[]; account_label: string | null }
  | { status: 'auth_required' | 'auth_expired'; tools: IntegrationToolSummary[]; reason?: string };

export type IntegrationApprovalDecision = 'allow_once' | 'allow_always' | 'deny';

export interface IntegrationApprovalRequest {
  id: string;
  interaction_id: string;
  origin: string;
  integration_id: string;
  integration_name: string;
  tool: string;
  arguments_preview: string;
  reason: string;
  expires_at: number;
}

export interface IntegrationApprovalEvent {
  requests: IntegrationApprovalRequest[];
}

/** Agente cuja configuração o servidor lê à procura de MCPs (`/api/integrations/catalog/agents`). */
export type AgentMcpAgent = 'claude' | 'codex' | 'antigravity' | 'pi' | 'omp' | 'kimi';

/** Variável ou cabeçalho como a integração guardaria; `to_enter` chega sem valor e a pessoa digita de novo. */
export interface AgentMcpValue {
  name: string;
  value: string;
  to_enter: boolean;
}

export type AgentMcpTransport =
  | { kind: 'local_stdio'; command: string[]; cwd?: string | null; env: AgentMcpValue[] }
  | {
    kind: 'remote_http';
    url: string;
    headers: AgentMcpValue[];
    bearer?: AgentMcpValue | null;
    oauth_client_id?: string | null;
    oauth: boolean;
  };

export interface AgentMcpSource {
  agent: AgentMcpAgent;
  account: string;
  file: string;
  project?: string | null;
  disabled?: boolean;
}

/** Um MCP achado nos agentes, uma vez só mesmo repetido em vários arquivos. */
export interface AgentMcpServer {
  name: string;
  suggested_id: string;
  transport?: AgentMcpTransport | null;
  unsupported?: string | null;
  dropped: string[];
  sources: AgentMcpSource[];
  added_as?: string | null;
}

export interface AgentMcpUnreadable {
  agent: AgentMcpAgent;
  account: string;
  file: string;
  reason: 'invalid' | 'unreadable';
}

export interface AgentMcpScan {
  servers: AgentMcpServer[];
  unreadable: AgentMcpUnreadable[];
}

/** Valores iniciais do formulário "Adicionar customizada" para um MCP achado nos agentes. */
export interface AgentMcpEditorDraft {
  id: string;
  name: string;
  transport: 'remote_http' | 'local_stdio';
  url: string;
  command: string[];
  cwd: string;
  /** Variáveis (local) ou cabeçalhos extras (remota), na ordem do agente. */
  values: AgentMcpValue[];
  auth: IntegrationAuthConfig['kind'];
  bearer: AgentMcpValue | null;
  clientId: string;
  /** O agente entrava por OAuth: o login dele não vem e o Hangar entra de novo. */
  oauthAgain: boolean;
  /** Nota pronta do topo do formulário. */
  from: string;
  /** Linha pronta dos ajustes que ficam de fora; vazia quando não há. */
  dropped: string;
}

const MAX_URL_BYTES = 2048;
const MAX_HEADER_NAME_BYTES = 256;
// Cabeçalhos reservados pelo transporte MCP ou pelo fluxo de autenticação do Hangar.
export const RESERVED_HTTP_HEADERS: ReadonlySet<string> = new Set([
  'authorization',
  'accept',
  'mcp-session-id',
  'mcp-protocol-version',
  'last-event-id',
]);
const HEADER_NAME_RE = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

export type ParseHeadersErrorKind = 'invalid_line' | 'invalid_name' | 'reserved_name' | 'invalid_value';

export type ParseHeadersResult =
  | { ok: true; names: string[]; map: Record<string, string> }
  | { ok: false; reason: ParseHeadersErrorKind; name?: string };

export type ParseEnvErrorKind = 'invalid_line' | 'invalid_key' | 'invalid_value';

export type ParseEnvResult =
  | { ok: true; keys: string[]; map: Record<string, string> }
  | { ok: false; reason: ParseEnvErrorKind; key?: string };

export type ParseCommandArgsResult =
  | { ok: true; args: string[] }
  | { ok: false; unclosedQuote: '"' | "'" };

export interface IntegrationUrlValidationResult {
  valid: boolean;
  insecure?: boolean;
}

/** Divide texto por linha, aparando bordas e descartando linhas vazias. */
export function parseLines(raw: string): string[] {
  return raw.split('\n').map((s) => s.trim()).filter(Boolean);
}

/** Separa escopos OAuth por espaços (RFC 6749), preservando vírgulas internas a um token. */
export function parseScopes(raw: string): string[] {
  return raw.split(/\s+/).map((s) => s.trim()).filter(Boolean);
}

/** Valida nome de cabeçalho HTTP segundo RFC 9110 (`tchar`) e recusa os reservados do MCP. */
export function isValidHeaderName(name: string): boolean {
  return name.length > 0
    && name.length <= MAX_HEADER_NAME_BYTES
    && HEADER_NAME_RE.test(name)
    && !RESERVED_HTTP_HEADERS.has(name.toLowerCase());
}

/** Lê linhas `Nome: Valor`, diferenciando linha malformada, nome inválido/reservado e valor inválido. */
export function parseHeaders(raw: string): ParseHeadersResult {
  const names: string[] = [];
  const map = Object.create(null) as Record<string, string>;
  for (const line of raw.split('\n')) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const sep = trimmed.indexOf(':');
    if (sep <= 0) return { ok: false, reason: 'invalid_line' };
    const name = trimmed.slice(0, sep).trim().toLowerCase();
    if (!name) return { ok: false, reason: 'invalid_line' };
    if (name.length > MAX_HEADER_NAME_BYTES || !HEADER_NAME_RE.test(name)) {
      return { ok: false, reason: 'invalid_name', name };
    }
    if (RESERVED_HTTP_HEADERS.has(name)) {
      return { ok: false, reason: 'reserved_name', name };
    }
    const val = trimmed.slice(sep + 1).trim();
    if (!val || /[\x00-\x08\x0a-\x1f\x7f]/.test(val)) {
      return { ok: false, reason: 'invalid_value', name };
    }
    if (!names.includes(name)) names.push(name);
    map[name] = val;
  }
  return { ok: true, names, map };
}

/** Lê linhas `CHAVE=VALOR`, preservando espaços finais do valor e removendo só `\r` final. */
export function parseEnvVars(raw: string): ParseEnvResult {
  const keys: string[] = [];
  const map = Object.create(null) as Record<string, string>;
  for (const line of raw.split('\n')) {
    // Só remove `\r` de quebra CRLF; espaços à direita do valor fazem parte da variável.
    const cleanLine = line.endsWith('\r') ? line.slice(0, -1) : line;
    if (!cleanLine.trim()) continue;
    const sep = cleanLine.indexOf('=');
    if (sep <= 0) return { ok: false, reason: 'invalid_line' };
    const key = cleanLine.slice(0, sep).trim();
    if (!key) return { ok: false, reason: 'invalid_line' };
    const val = cleanLine.slice(sep + 1);
    if (key.length > MAX_HEADER_NAME_BYTES || key.includes('=') || /[\s\x00-\x1f\x7f]/.test(key)) {
      return { ok: false, reason: 'invalid_key', key };
    }
    if (val.includes('\0')) {
      return { ok: false, reason: 'invalid_value', key };
    }
    if (!keys.includes(key)) keys.push(key);
    map[key] = val;
  }
  return { ok: true, keys, map };
}

/** Formata `command` de forma reversível para edição em texto único sem quebrar argumentos com espaços ou aspas. */
export function formatCommandArgs(command: string[]): string {
  return command
    .map((arg) => {
      if (arg.length > 0 && !/[\s"'\\]/.test(arg)) return arg;
      return `"${arg.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`;
    })
    .join(' ');
}

const isEscapedInDoubleQuotes = (text: string, idx: number): boolean =>
  text[idx] === '\\' && idx + 1 < text.length && (text[idx + 1] === '"' || text[idx + 1] === '\\');

function splitUnquotedLines(
  trimmed: string,
): { ok: true; lines: string[]; multiLine: boolean } | { ok: false; unclosedQuote: '"' | "'" } {
  const lines: string[] = [];
  let cur = '';
  let quote: '"' | "'" | null = null;
  let multiLine = false;

  for (let i = 0; i < trimmed.length; i++) {
    const ch = trimmed[i];
    if (quote === '"') {
      if (isEscapedInDoubleQuotes(trimmed, i)) {
        cur += ch + trimmed[++i];
      } else {
        if (ch === '"') quote = null;
        cur += ch;
      }
    } else if (quote === "'") {
      if (ch === "'") quote = null;
      cur += ch;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
      cur += ch;
    } else if (ch === '\\' && i + 1 < trimmed.length && /[ \t"'\\]/.test(trimmed[i + 1])) {
      cur += ch + trimmed[++i];
    } else if (ch === '\n') {
      multiLine = true;
      const line = cur.trim();
      if (line) lines.push(line);
      cur = '';
    } else {
      cur += ch;
    }
  }

  if (quote !== null) return { ok: false, unclosedQuote: quote };
  const last = cur.trim();
  if (last) lines.push(last);
  return { ok: true, lines, multiLine };
}

function tokenizeSingleLineArgs(trimmed: string): string[] {
  const args: string[] = [];
  let cur = '';
  let hasToken = false;
  let quote: '"' | "'" | null = null;

  for (let i = 0; i < trimmed.length; i++) {
    const ch = trimmed[i];
    if (quote === '"') {
      if (isEscapedInDoubleQuotes(trimmed, i)) {
        cur += trimmed[++i];
      } else if (ch === '"') {
        quote = null;
      } else {
        cur += ch;
      }
    } else if (quote === "'") {
      if (ch === "'") quote = null;
      else cur += ch;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
      hasToken = true;
    } else if (ch === '\\' && i + 1 < trimmed.length && /[ \t"'\\]/.test(trimmed[i + 1])) {
      // Só escapa separadores e aspas fora das aspas para não estragar caminhos Windows sem escape.
      cur += trimmed[++i];
      hasToken = true;
    } else if (/\s/.test(ch)) {
      if (hasToken) {
        args.push(cur);
        cur = '';
        hasToken = false;
      }
    } else {
      cur += ch;
      hasToken = true;
    }
  }
  if (hasToken) args.push(cur);
  return args;
}

/** Separa comando e argumentos (uma linha por argumento ou linha única com aspas), recusando aspas sem fechamento. */
export function parseCommandArgs(raw: string): ParseCommandArgsResult {
  if (!/\S/.test(raw)) return { ok: true, args: [] };
  // Não remove espaços finais antes da tokenização para preservar espaço final escapado (`arg\ `).
  const split = splitUnquotedLines(raw);
  if (!split.ok) return split;
  // Só ativa modo multilinha quando há mais de uma linha não-vazia, ignorando quebras externas (`npx -y server\n`).
  if (split.lines.length > 1) return { ok: true, args: split.lines };
  return { ok: true, args: tokenizeSingleLineArgs(raw) };
}

/** Valida URL HTTP(S) de transporte remoto e exige TLS ou loopback quando há autenticação ou cabeçalhos. */
export function isValidIntegrationUrl(
  url: string,
  opts: { hasAuthOrHeaders: boolean } = { hasAuthOrHeaders: false },
): IntegrationUrlValidationResult {
  const trimmed = url.trim();
  const byteLen = typeof TextEncoder !== 'undefined' ? new TextEncoder().encode(trimmed).length : trimmed.length;
  if (!trimmed || byteLen > MAX_URL_BYTES || /[\s\x00-\x1f\x7f]/.test(trimmed)) {
    return { valid: false };
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return { valid: false };
  }
  if (
    (parsed.protocol !== 'https:' && parsed.protocol !== 'http:')
    || !parsed.hostname
    || parsed.username
    || parsed.password
    || parsed.port === '0'
  ) {
    return { valid: false };
  }
  if (parsed.protocol === 'http:' && opts.hasAuthOrHeaders) {
    const host = parsed.hostname.toLowerCase();
    const isLoopback = host === 'localhost' || host === '127.0.0.1' || host === '::1' || host === '[::1]';
    if (!isLoopback) {
      return { valid: false, insecure: true };
    }
  }
  return { valid: true };
}

const READ_MS = 15_000;
const OAUTH_MS = 30_000;
const TEST_MS = 45_000;
// Leituras e gravações de segredos podem aguardar o chaveiro do sistema operacional.
const KEYRING_MS = 45_000;

const integrationPath = (id: string) => `/api/integrations/${encodeURIComponent(id)}`;
const approvalPath = (id: string) => `/api/integrations/approvals/${encodeURIComponent(id)}`;

const ERROR_TEXT: Record<string, () => string> = {
  auth_required: m.integrations_err_auth_required,
  auth_expired: m.integrations_err_auth_expired,
  integration_owner_only: m.integrations_err_owner_only,
  integration_disabled: m.integrations_err_disabled,
  integration_already_exists: m.integrations_err_already_exists,
  integration_google_credentials_unavailable: m.integrations_google_credentials_unavailable,
  integration_client_secret_required: m.integrations_client_secret_required,
  integration_secrets_key_lost: m.integrations_err_keyring,
  integration_secrets_unavailable: m.integrations_err_keyring,
  approval_stale: m.integrations_err_stale,
  approval_answered: m.integrations_err_answered,
  approval_lost: m.integrations_approval_lost,
  approval_not_found: m.integrations_approval_lost,
  integration_owner_offline: m.integrations_err_owner_offline,
  integration_owner_outdated: m.integrations_err_owner_outdated,
  integration_machine_unknown: m.integrations_err_machine_unknown,
};

/** Traduz os códigos de erro do servidor para integrações; código desconhecido retorna `undefined`. */
export function integrationFailureText(err: unknown): string | undefined {
  const { code, envelope, message } = (err ?? {}) as {
    code?: unknown;
    envelope?: { msg?: unknown };
    message?: unknown;
  };
  if (typeof code !== 'string' || !code) return undefined;
  if (code === 'approval_conflict') {
    const raw = typeof envelope?.msg === 'string' ? envelope.msg : typeof message === 'string' ? message : '';
    return /atualiz|stale/i.test(raw) ? m.integrations_err_stale() : m.integrations_err_answered();
  }
  return Object.prototype.hasOwnProperty.call(ERROR_TEXT, code) ? ERROR_TEXT[code]?.() : undefined;
}

/** Escolhe a URL HTTPS pública do servidor para o callback OAuth vindo do celular. */
export function resolveMobilePublicBaseUrl(
  server: Pick<Server, 'baseUrl'> & {
    remote?: Pick<LanInfo, 'url'> | LanInfo;
    connect?: Pick<LanInfo, 'url'> | LanInfo;
  },
): string | undefined {
  for (const candidate of [server.remote?.url, server.connect?.url, server.baseUrl]) {
    if (!candidate) continue;
    const trimmed = candidate.trim();
    try {
      const parsed = new URL(trimmed);
      if (parsed.protocol === 'https:' && parsed.hostname && !parsed.username && !parsed.password) {
        return trimmed.replace(/\/+$/, '');
      }
    } catch { /* endereço inválido não pode virar redirect_uri */ }
  }
  return undefined;
}

const isCard = (v: unknown): v is IntegrationApprovalRequest => {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return false;
  const r = v as Record<string, unknown>;
  return typeof r.id === 'string' && r.id.length > 0
    && typeof r.interaction_id === 'string' && r.interaction_id.length > 0
    && typeof r.origin === 'string'
    && typeof r.integration_id === 'string' && r.integration_id.length > 0
    && typeof r.integration_name === 'string'
    && typeof r.tool === 'string' && r.tool.length > 0
    && typeof r.arguments_preview === 'string'
    && typeof r.reason === 'string'
    && typeof r.expires_at === 'number' && Number.isFinite(r.expires_at);
};

/** Evento SSE `integrations_approvals` torto devolve `null`; cartão malformado sai da lista. */
export function parseIntegrationApprovalEvent(raw: string): IntegrationApprovalEvent | null {
  let parsed: unknown;
  try { parsed = JSON.parse(raw); } catch { return null; }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return null;
  const { requests } = parsed as { requests?: unknown };
  if (!Array.isArray(requests)) return null;
  return {
    requests: requests.filter(isCard).map((r) => ({
      id: r.id,
      interaction_id: r.interaction_id,
      origin: r.origin,
      integration_id: r.integration_id,
      integration_name: r.integration_name,
      tool: r.tool,
      arguments_preview: r.arguments_preview,
      reason: r.reason,
      expires_at: r.expires_at,
    })),
  };
}

const AGENT_ORDER: readonly AgentMcpAgent[] = ['claude', 'codex', 'antigravity', 'pi', 'omp', 'kimi'];
/** Nome de produto do agente (o mesmo das linhas de sessão); agente que este cliente não conhece aparece como veio. */
export const agentMcpAgentName = (agent: string): string =>
  (AGENT_ORDER as readonly string[]).includes(agent) ? providerName(agent as SessionInfo['provider']) : agent;

/** Só vai ao formulário o que tem transporte que o Hangar fala e ainda não está nas Integrações. */
export const canAddAgentMcpServer = (s: AgentMcpServer): boolean => !!s.transport && !s.unsupported && !s.added_as;

/** Endereço da linha: a URL, ou o comando juntado com espaço. */
export function agentMcpAddress(s: AgentMcpServer): string {
  const t = s.transport;
  if (!t) return '';
  return t.kind === 'remote_http' ? t.url : t.command.join(' ');
}

/** Origem resumida, como "Claude, Codex · 6 arquivos"; com um arquivo só, sem a contagem. */
export function agentMcpSourcesSummary(s: Pick<AgentMcpServer, 'sources'>): string {
  const present = new Set<string>(s.sources.map((src) => src.agent));
  const known = AGENT_ORDER.filter((a) => present.has(a));
  const unknown = [...present].filter((a) => !(AGENT_ORDER as readonly string[]).includes(a));
  const agents = [...known, ...unknown].map(agentMcpAgentName).join(', ');
  const files = new Set(s.sources.map((src) => src.file)).size;
  return files > 1 ? `${agents} · ${m.integrations_found_files({ n: files })}` : agents;
}

const withoutValueToEnter = (v: AgentMcpValue): AgentMcpValue => (v.to_enter && v.value ? { ...v, value: '' } : v);

/**
 * Preenche o formulário de criação com o MCP achado. A ordem da autenticação segue o contrato:
 * token, depois client ID manual, depois OAuth automático; sem nada disso, sem autenticação.
 */
export function agentMcpEditorDraft(s: AgentMcpServer): AgentMcpEditorDraft | null {
  const t = s.transport;
  if (!t || s.unsupported) return null;
  const base = {
    id: s.suggested_id,
    name: s.name,
    from: m.integrations_found_from_note({ from: agentMcpSourcesSummary(s) }),
    dropped: s.dropped.length > 0 ? m.integrations_found_dropped({ settings: s.dropped.join(', ') }) : '',
  };
  if (t.kind === 'local_stdio') {
    return {
      ...base,
      transport: 'local_stdio',
      url: '',
      command: t.command,
      cwd: t.cwd ?? '',
      values: t.env.map(withoutValueToEnter),
      auth: 'none',
      bearer: null,
      clientId: '',
      oauthAgain: false,
    };
  }
  const clientId = t.oauth_client_id?.trim() ?? '';
  const auth: IntegrationAuthConfig['kind'] = t.bearer
    ? 'bearer'
    : clientId
      ? 'oauth_manual_client'
      : t.oauth ? 'oauth_dcr' : 'none';
  return {
    ...base,
    transport: 'remote_http',
    url: t.url,
    command: [],
    cwd: '',
    values: t.headers.map(withoutValueToEnter),
    auth,
    bearer: t.bearer ? withoutValueToEnter(t.bearer) : null,
    clientId,
    oauthAgain: auth === 'oauth_dcr',
  };
}

/** Releitura devolve o mesmo objeto para o servidor que não mudou: a linha dele não redesenha. */
export function keepSameAgentMcpScan(prev: AgentMcpScan | null, next: AgentMcpScan): AgentMcpScan {
  if (!prev) return next;
  const old = new Map(prev.servers.map((s) => [s.suggested_id, s]));
  const servers = next.servers.map((s) => {
    const kept = old.get(s.suggested_id);
    return kept && JSON.stringify(kept) === JSON.stringify(s) ? kept : s;
  });
  const sameServers = servers.length === prev.servers.length && servers.every((s, i) => s === prev.servers[i]);
  const sameUnreadable = JSON.stringify(prev.unreadable) === JSON.stringify(next.unreadable);
  if (sameServers && sameUnreadable) return prev;
  return { servers, unreadable: sameUnreadable ? prev.unreadable : next.unreadable };
}

export async function listAgentMcpServers(s: Server): Promise<AgentMcpScan> {
  const res = await integrationsFetchForServer<Partial<AgentMcpScan>>(s, '/api/integrations/catalog/agents', undefined, READ_MS);
  return {
    servers: Array.isArray(res?.servers) ? res.servers : [],
    unreadable: Array.isArray(res?.unreadable) ? res.unreadable : [],
  };
}

export async function listCatalog(s: Server): Promise<IntegrationPreset[]> {
  const res = await integrationsFetchForServer<{ presets?: IntegrationPreset[] }>(s, '/api/integrations/catalog', undefined, READ_MS);
  return Array.isArray(res?.presets) ? res.presets : [];
}

export async function listIntegrations(s: Server): Promise<IntegrationView[]> {
  const res = await integrationsFetchForServer<{ integrations?: IntegrationView[] }>(s, '/api/integrations', undefined, KEYRING_MS);
  return Array.isArray(res?.integrations) ? res.integrations : [];
}

export async function createIntegration(s: Server, input: CreateIntegrationInput): Promise<IntegrationView> {
  const res = await integrationsFetchForServer<{ integration: IntegrationView }>(
    s,
    '/api/integrations',
    { method: 'POST', body: JSON.stringify(input) },
    KEYRING_MS,
  );
  return res.integration;
}

export async function updateIntegration(s: Server, id: string, patch: UpdateIntegrationInput): Promise<IntegrationView> {
  const res = await integrationsFetchForServer<{ integration: IntegrationView }>(
    s,
    integrationPath(id),
    { method: 'PATCH', body: JSON.stringify(patch) },
    KEYRING_MS,
  );
  return res.integration;
}

export function deleteIntegration(s: Server, id: string): Promise<{ ok: boolean; id: string }> {
  return integrationsFetchForServer<{ ok: boolean; id: string }>(s, integrationPath(id), { method: 'DELETE' }, KEYRING_MS);
}

export function startIntegrationOAuth(s: Server, id: string, input: OAuthStartInput): Promise<OAuthStartResult> {
  return integrationsFetchForServer<OAuthStartResult>(
    s,
    `${integrationPath(id)}/oauth/start`,
    { method: 'POST', body: JSON.stringify(input) },
    OAUTH_MS,
  );
}

export function openIntegrationOAuthOnDesktop(s: Server, id: string, authorizeUrl?: string): Promise<{ ok: boolean }> {
  return integrationsFetchForServer<{ ok: boolean }>(
    s,
    `${integrationPath(id)}/oauth/open-on-desktop`,
    { method: 'POST', body: JSON.stringify(authorizeUrl ? { authorize_url: authorizeUrl } : {}) },
    OAUTH_MS,
  );
}

export async function testIntegration(s: Server, id: string): Promise<TestIntegrationResult> {
  try {
    const res = await integrationsFetchForServer<{ tools?: IntegrationToolSummary[]; account_label?: string | null }>(
      s,
      `${integrationPath(id)}/test`,
      { method: 'POST' },
      TEST_MS,
    );
    return { status: 'ready', tools: Array.isArray(res?.tools) ? res.tools : [], account_label: res?.account_label ?? null };
  } catch (err) {
    const { status, code, envelope, message } = (err ?? {}) as {
      status?: unknown;
      code?: unknown;
      envelope?: { msg?: unknown };
      message?: unknown;
    };
    // 424 evita confundir token externo ausente/expirado com 401 da sessão do Hangar.
    if (status === 424 && (code === 'auth_required' || code === 'auth_expired')) {
      const reason = typeof envelope?.msg === 'string' && envelope.msg
        ? envelope.msg
        : typeof message === 'string'
          ? message.replace(/^424:\s*/, '')
          : undefined;
      return { status: code, tools: [], ...(reason ? { reason } : {}) };
    }
    throw err;
  }
}

export async function listIntegrationTools(s: Server, id: string): Promise<IntegrationToolSummary[]> {
  const res = await integrationsFetchForServer<{ tools?: IntegrationToolSummary[] }>(
    s,
    `${integrationPath(id)}/tools`,
    undefined,
    READ_MS,
  );
  return Array.isArray(res?.tools) ? res.tools : [];
}

export function answerIntegrationApproval(
  s: Server,
  requestId: string,
  answer: { interaction_id: string; decision: IntegrationApprovalDecision },
): Promise<{ ok: boolean; decision: IntegrationApprovalDecision }> {
  return integrationsFetchForServer<{ ok: boolean; decision: IntegrationApprovalDecision }>(
    s,
    approvalPath(requestId),
    { method: 'POST', body: JSON.stringify(answer) },
    READ_MS,
  );
}

export function cancelIntegrationApproval(s: Server, requestId: string): Promise<{ ok: boolean }> {
  return integrationsFetchForServer<{ ok: boolean }>(s, approvalPath(requestId), { method: 'DELETE' }, READ_MS);
}

/** C7: as outras máquinas do dono com o que cada uma repassa a esta. Servidor sem a rota (404/405): lista vazia. */
export async function listRemoteIntegrations(s: Server): Promise<RemoteMachine[]> {
  try {
    const res = await integrationsFetchForServer<unknown>(s, '/api/integrations/remote', undefined, READ_MS);
    return Array.isArray(res) ? (res as RemoteMachine[]).filter((mc) => Array.isArray(mc?.integrations)) : [];
  } catch (e) {
    if (isMissingRoute(e)) return [];
    throw e;
  }
}

/** C3b: liga ou desliga "Usar daqui" (`<id>@<server_id>`); devolve as escondidas. */
export async function setRemoteHidden(s: Server, key: string, hidden: boolean): Promise<string[]> {
  const res = await integrationsFetchForServer<{ remote_hidden?: string[] }>(
    s,
    '/api/integrations/remote/hidden',
    { method: 'PUT', body: JSON.stringify({ key, hidden }) },
    READ_MS,
  );
  return Array.isArray(res?.remote_hidden) ? res.remote_hidden : [];
}

/** C4: copia a integração (configuração e login) para as máquinas `to` (`server_id`). */
export async function copyIntegration(s: Server, id: string, to: string[]): Promise<IntegrationCopyResult[]> {
  const res = await integrationsFetchForServer<{ results?: IntegrationCopyResult[] }>(
    s,
    `${integrationPath(id)}/copy`,
    { method: 'POST', body: JSON.stringify({ to }) },
    KEYRING_MS,
  );
  return Array.isArray(res?.results) ? res.results : [];
}

/** "Copiar para esta máquina": pede à dona `serverId` a cópia de `id`; o resultado é o da dona. */
export async function copyIntegrationHere(s: Server, serverId: string, id: string): Promise<IntegrationCopyResult[]> {
  const res = await integrationsFetchForServer<IntegrationCopyResult | null>(
    s,
    '/api/integrations/remote/copy-here',
    { method: 'POST', body: JSON.stringify({ server_id: serverId, id }) },
    KEYRING_MS,
  );
  return res?.server_id ? [res] : [];
}

/** A máquina `serverId` usa a integração por repasse. Sem `share` (servidor anterior), vale para todas. */
export function shareIncludes(share: IntegrationShare | undefined, serverId: string): boolean {
  if (!share || share.mode === 'all') return true;
  return share.mode === 'only' && share.machines.includes(serverId);
}

/**
 * O repasse depois de ligar ou desligar `serverId`. `known` são as máquinas da frota: com todas ligadas volta a
 * `all` (a máquina nova também recebe), e sem nenhuma vira `none`.
 */
export function toggleShare(share: IntegrationShare | undefined, serverId: string, on: boolean, known: string[]): IntegrationShare {
  const base = !share || share.mode === 'all' ? known : share.mode === 'only' ? share.machines : [];
  const next = on ? (base.includes(serverId) ? [...base] : [...base, serverId]) : base.filter((id) => id !== serverId);
  if (known.every((id) => next.includes(id))) return { mode: 'all', machines: [] };
  if (next.length === 0) return { mode: 'none', machines: [] };
  return { mode: 'only', machines: next };
}

/** Comando local ou endereço de loopback: não existe em outra máquina, então a cópia é recusada. */
export function integrationIsLocalOnly(view: Pick<IntegrationView, 'transport'>): boolean {
  if (view.transport.kind === 'local_stdio') return true;
  if (view.transport.kind !== 'remote_http') return false;
  let host: string;
  try {
    host = new URL(view.transport.url).hostname.toLowerCase().replace(/^\[|\]$/g, '').replace(/\.$/, '');
  } catch {
    return false;
  }
  // IPv4 dentro de IPv6 (`::ffff:127.0.0.1`, que a URL escreve `::ffff:7f00:1`) é o mesmo loopback.
  return host === 'localhost' || host.endsWith('.localhost') || /^(::ffff:)?127\.\d+\.\d+\.\d+$/.test(host)
    || /^::ffff:7f[0-9a-f]{2}:[0-9a-f]{1,4}$/.test(host)
    || host === '0.0.0.0' || host === '::1' || host === '::' || host === '::ffff:0:0' || host === '::ffff:0.0.0.0';
}

/** O Slack troca o token a cada renovação: as cópias dependem do reenvio. */
export function integrationRotatesToken(view: Pick<IntegrationView, 'transport'>): boolean {
  return view.transport.kind === 'builtin' && view.transport.service === 'slack';
}

/** A máquina `serverId` já tem uma cópia com o mesmo login: está no grupo, ou a última cópia para ela deu certo. */
export function hasLoginCopy(view: Pick<IntegrationView, 'login_members' | 'copies'>, serverId: string): boolean {
  return (
    (view.login_members?.includes(serverId) ?? false) ||
    (view.copies?.some((copy) => copy.server_id === serverId && copy.status === 'copied') ?? false)
  );
}

/** Linha de estado da máquina: desligada (com o visto por último), antiga ou online. */
export function remoteMachineStatusText(machine: Pick<RemoteMachine, 'online' | 'last_seen' | 'outdated'>): string {
  if (!machine.online) {
    const seen = machine.last_seen ? Date.parse(machine.last_seen) : NaN;
    return Number.isFinite(seen) ? m.integrations_remote_offline_seen({ ago: relativeTime(seen / 1000) }) : m.integrations_remote_offline();
  }
  return machine.outdated ? m.integrations_remote_outdated() : m.integrations_remote_online();
}

export type RemotePillTone = 'ok' | 'warning' | 'danger' | 'neutral';

/** Pílula da integração remota: "Usar daqui" desligado, dona fora do ar, ou o estado dela na dona. */
export function remoteIntegrationPill(
  machine: Pick<RemoteMachine, 'online' | 'name'>,
  item: Pick<RemoteIntegration, 'status' | 'hidden_here'>,
): { text: string; tone: RemotePillTone } {
  if (item.hidden_here) return { text: m.integrations_remote_hidden(), tone: 'neutral' };
  if (!machine.online) return { text: m.integrations_remote_offline_pill(), tone: 'neutral' };
  switch (item.status) {
    case 'ready': return { text: m.integrations_remote_available(), tone: 'ok' };
    case 'auth_required':
    case 'auth_expired': return { text: m.integrations_remote_needs_login({ machine: machine.name }), tone: 'warning' };
    case 'disabled': return { text: m.integrations_remote_disabled({ machine: machine.name }), tone: 'neutral' };
    default: return { text: m.integrations_remote_error({ machine: machine.name }), tone: 'danger' };
  }
}

/** A cópia chegou ou vai chegar sozinha quando a máquina voltar. */
export const copyResultOk = (r: IntegrationCopyResult): boolean => r.status === 'copied' || r.status === 'queued';

/** O que a cópia deu em `machine` (apelido), numa frase. */
export function copyResultText(r: IntegrationCopyResult, machine: string, id: string): string {
  switch (r.status) {
    case 'copied': return m.integrations_copy_result_copied({ machine });
    case 'queued': return m.integrations_copy_result_queued({ machine });
    case 'old_version': return m.integrations_copy_result_old_version({ machine });
    case 'conflict': return m.integrations_copy_result_conflict({ machine, id });
    case 'local_only': return m.integrations_copy_result_local_only({ machine });
    case 'preset_unavailable': return m.integrations_copy_result_preset_unavailable({ machine });
    default: return m.integrations_copy_result_failed({ machine, message: r.message ?? r.status });
  }
}

/** Linha do registro da cópia no detalhe; a que chegou não tem linha (a máquina aparece como "tem uma cópia"). */
export function copyRecordText(r: IntegrationCopyRecord, machine: string, id: string): string | null {
  if (r.status === 'copied') return null;
  if (r.status === 'queued') return m.integrations_copies_queued({ machine });
  if (r.status === 'failed') return m.integrations_copies_failed({ machine, message: r.message ?? '' });
  return copyResultText(r, machine, id);
}

/**
 * Criação de um preset do app do Hangar: só o "Conectar". Com `hangar_app.service`, o serviço nativo; sem
 * `hangar_app`, só nos do Google (o `/catalog` não o manda neles), o MCP remoto no endereço do preset. Outro preset
 * assim é de um servidor mais novo e fica sem criar.
 */
export function hangarAppIntegrationInput(
  preset: Pick<IntegrationPreset, 'id' | 'name' | 'hangar_app' | 'auth_kind' | 'url'>,
  id: string,
): CreateIntegrationInput | null {
  const service = preset.hangar_app?.service;
  const transport: IntegrationTransportInput | null = service
    ? { kind: 'builtin', service }
    : !preset.hangar_app && isGoogleHangarApp(preset.id, preset.auth_kind)
      ? { kind: 'remote_http', url: preset.url }
      : null;
  if (!transport) return null;
  return {
    id,
    name: preset.name,
    preset: preset.id,
    transport,
    auth: { kind: 'oauth_hangar_app' },
  };
}

const KNOWN_TRANSPORTS: ReadonlySet<string> = new Set(['remote_http', 'local_stdio', 'builtin']);
const KNOWN_AUTHS: ReadonlySet<string> = new Set(['none', 'bearer', 'oauth_dcr', 'oauth_manual_client', 'oauth_hangar_app']);

/**
 * Login que abre no navegador: OAuth de MCP remoto ou o app do Hangar, que o servidor só aceita no serviço nativo ou
 * no MCP remoto do preset.
 */
export function supportsIntegrationOAuth(i: Pick<IntegrationView, 'transport' | 'auth'>): boolean {
  if (!KNOWN_TRANSPORTS.has(i.transport.kind)) return false;
  return i.auth.kind === 'oauth_hangar_app'
    || (i.transport.kind === 'remote_http' && (i.auth.kind === 'oauth_dcr' || i.auth.kind === 'oauth_manual_client'));
}

/**
 * Criação de um preset com cliente OAuth próprio (Google pelo projeto próprio): o Client ID digitado, com o segredo
 * opcional, ou o de outra integração do Google já salva.
 */
export function presetIntegrationInput(
  preset: Pick<IntegrationPreset, 'id' | 'name' | 'url' | 'default_scopes'>,
  id: string,
  credentials: { clientId: string; clientSecret?: string } | { reuseFrom: string },
): CreateIntegrationInput {
  const reuseFrom = 'reuseFrom' in credentials ? credentials.reuseFrom : null;
  const clientId = 'clientId' in credentials ? credentials.clientId.trim() : '';
  const clientSecret = 'clientSecret' in credentials ? credentials.clientSecret?.trim() : '';
  return {
    id,
    name: preset.name,
    preset: preset.id,
    transport: { kind: 'remote_http', url: preset.url, header_names: [] },
    auth: { kind: 'oauth_manual_client', client_id: clientId, scopes: preset.default_scopes },
    policy: 'read_free_ask_write',
    pinned: false,
    projects: [],
    ...(reuseFrom ? { reuse_google_credentials_from: reuseFrom } : {}),
    ...(clientSecret ? { secrets: { oauth_client_secret: clientSecret } } : {}),
  };
}

/** Google pelo app do Hangar, sem verificação: o login passa pelo aviso de "app não verificado". O mesmo que o desktop. */
export function isGoogleHangarApp(preset: string | null | undefined, authKind: string): boolean {
  return authKind === 'oauth_hangar_app' && !!preset?.startsWith('google-');
}

/** Integração de tipo que este app não conhece (servidor mais novo): a tela pede atualização em vez de quebrar. */
export function isUnknownIntegration(i: Pick<IntegrationView, 'transport' | 'auth'>): boolean {
  return !KNOWN_TRANSPORTS.has(i.transport?.kind) || !KNOWN_AUTHS.has(i.auth?.kind);
}

/** Entrada do catálogo que o próprio servidor não leu (o motivo vem em `last_error`): só dá para apagar. */
export function isUnreadableIntegration(i: Pick<IntegrationView, 'transport'>): boolean {
  return (i.transport?.kind as string) === 'unreadable';
}

/** Por que a integração não abre neste app; `null` quando ela é de um tipo conhecido. */
export function unknownIntegrationText(i: Pick<IntegrationView, 'transport' | 'auth'>): string | null {
  if (isUnreadableIntegration(i)) return m.integrations_unreadable();
  return isUnknownIntegration(i) ? m.integrations_unknown_kind() : null;
}

// Página de Integrações: agrupar a lista, faixa de atenção, catálogo, cartão do Google e miniatura do vídeo.

type GroupedPreset = Pick<IntegrationPreset, 'id' | 'group' | 'hidden'>;

// Servidor antigo não manda `group`: os seis presets do Google se reconhecem pelo id.
const GOOGLE_PRESET_IDS: ReadonlySet<string> = new Set([
  'google-gmail', 'google-drive', 'google-calendar', 'google-gmail-app', 'google-drive-app', 'google-calendar-app',
]);

/** Grupo do preset: o `group` do servidor ou, sem ele, `google` para os seis presets do Google. */
export function presetGroup(p: Pick<IntegrationPreset, 'id' | 'group'>): string | null {
  return p.group ?? (GOOGLE_PRESET_IDS.has(p.id) ? 'google' : null);
}

const isGoogleFamily = (p: Pick<IntegrationPreset, 'id' | 'group'>) => presetGroup(p) === 'google';

/** Erro, ou login pendente que falhou com motivo: fazer login de novo não resolve sozinho. */
export function integrationIsBroken(i: Pick<IntegrationView, 'status' | 'last_error'>): boolean {
  return i.status === 'error' || (i.status === 'auth_required' && !!i.last_error);
}

/**
 * Problema de login (vencido, ou pendente que falhou com motivo): entra na faixa de atenção. Erro sozinho (o servidor
 * MCP não respondeu) fica só como "Erro" na lista e no detalhe: fazer login não o resolve.
 */
export function integrationNeedsAttention(i: Pick<IntegrationView, 'status' | 'last_error'>): boolean {
  return i.status === 'auth_expired' || (i.status === 'auth_required' && !!i.last_error);
}

const CATEGORY_LABELS: Record<string, () => string> = {
  productivity: m.integrations_category_productivity,
  dev: m.integrations_category_dev,
  cloud: m.integrations_category_cloud,
  design: m.integrations_category_design,
};
/** Categorias com rótulo, na ordem dos filtros. */
export const INTEGRATION_CATEGORIES: readonly string[] = Object.keys(CATEGORY_LABELS);

/** Rótulo da categoria do catálogo; categoria que este cliente não conhece fica sem rótulo. */
export function integrationCategoryLabel(category: string | null | undefined): string | null {
  return category && Object.prototype.hasOwnProperty.call(CATEGORY_LABELS, category) ? CATEGORY_LABELS[category]() : null;
}

export interface IntegrationGroup {
  /** `google`, a categoria, ou `null` para as sem rótulo conhecido. */
  key: string | null;
  label: string | null;
  items: IntegrationView[];
}

/** "Suas integrações" agrupadas: Google primeiro, depois as categorias; sem rótulo conhecido vão no fim, sem título. */
export function groupIntegrations(
  list: readonly IntegrationView[],
  presets: readonly Pick<IntegrationPreset, 'id' | 'category' | 'group'>[],
): IntegrationGroup[] {
  const categoryOf = new Map(presets.map((p) => [p.id, isGoogleFamily(p) ? 'google' : p.category]));
  const byKey = new Map<string, IntegrationView[]>();
  const loose: IntegrationView[] = [];
  for (const item of list) {
    const key = item.preset ? categoryOf.get(item.preset) : undefined;
    if (key && (key === 'google' || integrationCategoryLabel(key))) {
      const bucket = byKey.get(key);
      if (bucket) bucket.push(item);
      else byKey.set(key, [item]);
    } else {
      loose.push(item);
    }
  }
  const groups: IntegrationGroup[] = ['google', ...INTEGRATION_CATEGORIES].flatMap((key) => {
    const items = byKey.get(key);
    if (!items) return [];
    return [{ key, label: key === 'google' ? m.integrations_google_title() : integrationCategoryLabel(key), items }];
  });
  return loose.length ? [...groups, { key: null, label: null, items: loose }] : groups;
}

const addable = (p: GroupedPreset) => !p.hidden && !isGoogleFamily(p);

/** Grade do catálogo: o que dá para adicionar, fora o Google (que tem cartão próprio), pela busca e pela categoria. */
export function catalogGridPresets<T extends Pick<IntegrationPreset, 'id' | 'name' | 'description' | 'category' | 'hidden' | 'group'>>(
  presets: readonly T[],
  filter: { query?: string; category?: string | null } = {},
): T[] {
  const q = fold(filter.query?.trim() ?? '');
  return presets.filter((p) => addable(p)
    && (!filter.category || p.category === filter.category)
    && (!q || fold(`${p.name} ${p.id} ${p.description}`).includes(q)));
}

/** Categorias com rótulo que a grade tem, na ordem fixa: o filtro não oferece categoria vazia. */
export function catalogCategories(presets: readonly Pick<IntegrationPreset, 'id' | 'category' | 'hidden' | 'group'>[]): string[] {
  const present = new Set(presets.filter(addable).map((p) => p.category));
  return INTEGRATION_CATEGORIES.filter((c) => present.has(c));
}

type GooglePreset = GroupedPreset & Pick<IntegrationPreset, 'auth_kind'>;

/** Os da família Google que o servidor serve, na ordem do catálogo: os de um clique ou os de projeto próprio. */
function googlePresets<T extends GooglePreset>(presets: readonly T[], app: boolean): T[] {
  return presets.filter((p) => !p.hidden && isGoogleFamily(p) && (p.auth_kind === 'oauth_hangar_app') === app);
}

/**
 * Serviços do cartão do Google: os de um clique quando o servidor os serve; sem eles (build sem o segredo do app),
 * os de projeto próprio, que seguem pelo formulário.
 */
export function googleCardPresets<T extends GooglePreset>(presets: readonly T[]): { mode: 'app' | 'own'; presets: T[] } | null {
  const app = googlePresets(presets, true);
  if (app.length) return { mode: 'app', presets: app };
  const own = googlePresets(presets, false);
  return own.length ? { mode: 'own', presets: own } : null;
}

/** Os de projeto próprio que o servidor serve, na ordem do catálogo. */
export const googleOwnPresets = <T extends GooglePreset>(presets: readonly T[]): T[] => googlePresets(presets, false);

export type PresetConnection =
  | { kind: 'none' }
  | { kind: 'connected' | 'broken' | 'needs_login' | 'off'; integration: IntegrationView };

/**
 * Estado de um serviço no catálogo pelas integrações dele: conectada vence a com erro, que vence login pendente, que
 * vence desligada. Erro (ou login que falhou com motivo) não vira "falta login": fazer login não resolve.
 */
export function presetConnection(presetId: string, list: readonly IntegrationView[]): PresetConnection {
  const mine = list.filter((i) => i.preset === presetId);
  const ready = mine.find((i) => i.status === 'ready');
  if (ready) return { kind: 'connected', integration: ready };
  const broken = mine.find(integrationIsBroken);
  if (broken) return { kind: 'broken', integration: broken };
  const pending = mine.find((i) => i.status !== 'disabled');
  if (pending) return { kind: 'needs_login', integration: pending };
  return mine[0] ? { kind: 'off', integration: mine[0] } : { kind: 'none' };
}

/** Identificador livre para mais uma conta do mesmo serviço: `gmail`, `gmail-2`, `gmail-3`… */
export function suggestIntegrationId(baseId: string, existingIds: Iterable<string>): string {
  const used = new Set(existingIds);
  if (!used.has(baseId)) return baseId;
  for (let i = 2; i < 1000; i++) {
    const candidate = `${baseId}-${i}`;
    if (!used.has(candidate)) return candidate;
  }
  return baseId;
}

/** Id do vídeo de um link do YouTube (youtu.be, watch, embed, shorts); outro endereço devolve `null`. */
export function youtubeVideoId(url: string | null | undefined): string | null {
  if (!url) return null;
  let parsed: URL;
  try { parsed = new URL(url); } catch { return null; }
  if (parsed.protocol !== 'https:') return null;
  const host = parsed.hostname.replace(/^(www|m)\./, '');
  let id: string | null = null;
  if (host === 'youtu.be') id = parsed.pathname.split('/')[1] ?? null;
  else if (/^youtube(-nocookie)?\.com$/.test(host)) {
    id = parsed.pathname === '/watch'
      ? parsed.searchParams.get('v')
      : /^\/(?:embed|shorts|live)\/([^/]+)/.exec(parsed.pathname)?.[1] ?? null;
  }
  return id && /^[A-Za-z0-9_-]{11}$/.test(id) ? id : null;
}

/** Miniatura pública do vídeo do YouTube, ou `null` quando o link não é de um vídeo. */
export function youtubeThumbnailUrl(url: string | null | undefined): string | null {
  const id = youtubeVideoId(url);
  return id ? `https://i.ytimg.com/vi/${id}/hqdefault.jpg` : null;
}

/** Agentes que têm algum MCP achado, na ordem fixa, para o filtro "Mostrar de". */
export function agentMcpAgents(servers: readonly Pick<AgentMcpServer, 'sources'>[]): AgentMcpAgent[] {
  const present = new Set(servers.flatMap((s) => s.sources.map((src) => src.agent)));
  return AGENT_ORDER.filter((a) => present.has(a));
}
