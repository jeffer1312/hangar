// Webhooks pelo Hangar Connect: pontes HTTP com URL pública fixa, inspetor e reenvio.
import { apiFetchForServer } from './api';
import type { Server } from './servers';

export type WebhookScope = 'machine' | 'session';

export interface WebhooksStatus {
  connect_linked: boolean;
  connect_running: boolean;
  connect_enabled: boolean;
  hook_host?: string | null;
  hook_published: boolean;
  hook_reached: boolean;
  listener_open: boolean;
  listener_error?: string | null;
  connect_error?: string | null;
}

export interface WebhookBridge {
  id: string;
  token: string;
  name: string;
  port: number;
  target_path: string;
  scope: WebhookScope;
  session_name?: string | null;
  paused: boolean;
  allowed_methods: string[];
  rate_limit_per_min?: number | null;
  max_body_bytes: number;
  allowed_ips: string[];
  url?: string | null;
  request_count: number;
  last_status?: number | null;
  last_request_at_ms?: number | null;
  created_at: number;
  updated_at: number;
}

export interface CapturedWebhookRequest {
  id: string;
  webhook_id: string;
  received_at_ms: number;
  method: string;
  subpath: string;
  query?: string | null;
  target_url: string;
  source_ip?: string | null;
  status?: number | null;
  error?: string | null;
  duration_ms: number;
  is_replay: boolean;
  replay_of?: string | null;
  request_headers: [string, string][];
  request_body: string;
  request_body_is_binary: boolean;
  request_body_truncated: boolean;
  request_size: number;
  response_headers: [string, string][];
  response_body: string;
  response_body_is_binary: boolean;
  response_body_truncated: boolean;
  response_size: number;
}

export interface CreateWebhookInput {
  name: string;
  port: number;
  target_path?: string;
  scope?: WebhookScope;
  session_name?: string;
  allowed_methods?: string[];
  rate_limit_per_min?: number;
  max_body_bytes?: number;
  allowed_ips?: string[];
}

export interface WebhooksListResponse {
  status: WebhooksStatus;
  webhooks: WebhookBridge[];
}

export interface WebhookRequestsResponse {
  requests: CapturedWebhookRequest[];
  capacity: number;
}

const WAIT = 15_000;
const PUBLISH_WAIT = 60_000;
const enc = encodeURIComponent;

export function listWebhooks(server: Server): Promise<WebhooksListResponse> {
  return apiFetchForServer<WebhooksListResponse>(server, '/api/webhooks', undefined, WAIT);
}

export function createWebhook(
  server: Server,
  input: CreateWebhookInput,
): Promise<{ webhook: WebhookBridge; status: WebhooksStatus }> {
  return apiFetchForServer<{ webhook: WebhookBridge; status: WebhooksStatus }>(
    server,
    '/api/webhooks',
    { method: 'POST', body: JSON.stringify(input) },
    PUBLISH_WAIT,
  );
}

export function pauseWebhook(server: Server, id: string): Promise<{ webhook: WebhookBridge }> {
  return apiFetchForServer<{ webhook: WebhookBridge }>(
    server,
    `/api/webhooks/${enc(id)}/pause`,
    { method: 'POST', body: '{}' },
    WAIT,
  );
}

export function resumeWebhook(server: Server, id: string): Promise<{ webhook: WebhookBridge }> {
  return apiFetchForServer<{ webhook: WebhookBridge }>(
    server,
    `/api/webhooks/${enc(id)}/resume`,
    { method: 'POST', body: '{}' },
    WAIT,
  );
}

export function rotateWebhook(server: Server, id: string): Promise<{ webhook: WebhookBridge }> {
  return apiFetchForServer<{ webhook: WebhookBridge }>(
    server,
    `/api/webhooks/${enc(id)}/rotate`,
    { method: 'POST', body: '{}' },
    WAIT,
  );
}

export function deleteWebhook(server: Server, id: string): Promise<{ ok: true }> {
  return apiFetchForServer<{ ok: true }>(
    server,
    `/api/webhooks/${enc(id)}`,
    { method: 'DELETE' },
    WAIT,
  );
}

export function listWebhookRequests(
  server: Server,
  id: string,
  limit = 50,
): Promise<WebhookRequestsResponse> {
  return apiFetchForServer<WebhookRequestsResponse>(
    server,
    `/api/webhooks/${enc(id)}/requests?limit=${limit}`,
    undefined,
    WAIT,
  );
}

export function clearWebhookRequests(server: Server, id: string): Promise<{ ok: true }> {
  return apiFetchForServer<{ ok: true }>(
    server,
    `/api/webhooks/${enc(id)}/requests`,
    { method: 'DELETE' },
    WAIT,
  );
}

export function replayWebhookRequest(
  server: Server,
  webhookId: string,
  requestId: string,
): Promise<{ request: CapturedWebhookRequest }> {
  return apiFetchForServer<{ request: CapturedWebhookRequest }>(
    server,
    `/api/webhooks/${enc(webhookId)}/requests/${enc(requestId)}/replay`,
    { method: 'POST', body: '{}' },
    WAIT,
  );
}

/** Monta um comando cURL reproduzível a partir de uma requisição capturada no inspetor. */
export function buildWebhookCurl(req: CapturedWebhookRequest): string {
  const esc = (s: string) => `'${s.replace(/'/g, "'\\''")}'`;
  const parts = [`curl -X ${esc(req.method)}`, esc(req.target_url)];
  for (const [k, v] of req.request_headers) {
    if (k.toLowerCase() === 'content-length' || k.toLowerCase() === 'host') continue;
    parts.push(`-H ${esc(`${k}: ${v}`)}`);
  }
  if (req.request_body && !req.request_body_is_binary) {
    parts.push(`--data-raw ${esc(req.request_body)}`);
  }
  return parts.join(' \\\n  ');
}
