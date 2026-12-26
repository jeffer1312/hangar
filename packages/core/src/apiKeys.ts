// Cadastro central de chaves de API por provedor e vínculos com os recursos do servidor.
import { apiFetchForServer } from './api';
import type { Server } from './servers';

export type ApiKeyProvider =
  | 'openrouter'
  | 'openai'
  | 'anthropic'
  | 'groq'
  | 'elevenlabs'
  | 'typesafe'
  | 'custom';

export type ApiKeyFeature =
  | 'memory_semantic'
  | 'memory_dream'
  | 'jev_main'
  | 'jev_aux'
  | 'voice_transcription'
  | 'voice_org'
  | 'voice_briefing'
  | 'voice_tts';

export interface ApiKeyEntry {
  id: string;
  provider: ApiKeyProvider;
  name: string;
  base_url: string;
  tail: string;
  masked: string;
  usages: ApiKeyFeature[];
  created_at: number;
  updated_at: number;
}

export interface ApiKeyProviderInfo {
  id: ApiKeyProvider;
  label: string;
  default_base_url: string;
  requires_base_url: boolean;
}

export interface ApiKeysSnapshot {
  keys: ApiKeyEntry[];
  bindings: Record<ApiKeyFeature, string | null>;
  providers: ApiKeyProviderInfo[];
  compatibility: Record<ApiKeyFeature, ApiKeyProvider[]>;
}

export interface CreateApiKeyInput {
  provider: ApiKeyProvider;
  name?: string;
  base_url?: string;
  secret: string;
  bind_feature?: ApiKeyFeature;
}

export interface CreateApiKeyResponse extends ApiKeysSnapshot {
  created_id: string;
}

export interface UpdateApiKeyInput {
  name?: string;
  base_url?: string;
  secret?: string;
}

export const API_KEY_FEATURE_PROVIDERS: Record<ApiKeyFeature, ApiKeyProvider[]> = {
  memory_semantic: ['openrouter'],
  memory_dream: ['anthropic'],
  jev_main: ['typesafe', 'openrouter'],
  jev_aux: ['openrouter', 'openai', 'groq', 'custom'],
  voice_transcription: ['groq', 'openrouter', 'openai', 'elevenlabs', 'custom'],
  voice_org: ['openrouter', 'openai', 'groq', 'custom'],
  voice_briefing: ['openrouter', 'openai', 'groq', 'custom'],
  voice_tts: ['elevenlabs'],
};

const WAIT = 15_000;
const enc = encodeURIComponent;

export function compatibleApiKeys(
  snapshot: ApiKeysSnapshot | null | undefined,
  feature: ApiKeyFeature,
): ApiKeyEntry[] {
  if (!snapshot) return [];
  const allowed = snapshot.compatibility?.[feature] ?? API_KEY_FEATURE_PROVIDERS[feature];
  return snapshot.keys.filter((k) => allowed.includes(k.provider));
}

export function listApiKeys(server: Server): Promise<ApiKeysSnapshot> {
  return apiFetchForServer<ApiKeysSnapshot>(server, '/api/api-keys', undefined, WAIT);
}

export function createApiKey(
  server: Server,
  input: CreateApiKeyInput,
): Promise<CreateApiKeyResponse> {
  return apiFetchForServer<CreateApiKeyResponse>(
    server,
    '/api/api-keys',
    { method: 'POST', body: JSON.stringify(input) },
    WAIT,
  );
}

export function updateApiKey(
  server: Server,
  id: string,
  input: UpdateApiKeyInput,
): Promise<ApiKeysSnapshot> {
  return apiFetchForServer<ApiKeysSnapshot>(
    server,
    `/api/api-keys/${enc(id)}`,
    { method: 'PATCH', body: JSON.stringify(input) },
    WAIT,
  );
}

export function deleteApiKey(server: Server, id: string): Promise<ApiKeysSnapshot> {
  return apiFetchForServer<ApiKeysSnapshot>(
    server,
    `/api/api-keys/${enc(id)}`,
    { method: 'DELETE' },
    WAIT,
  );
}

export function bindApiKey(
  server: Server,
  feature: ApiKeyFeature,
  keyId: string | null,
): Promise<ApiKeysSnapshot> {
  return apiFetchForServer<ApiKeysSnapshot>(
    server,
    `/api/api-keys/bindings/${enc(feature)}`,
    { method: 'PUT', body: JSON.stringify({ key_id: keyId }) },
    WAIT,
  );
}
