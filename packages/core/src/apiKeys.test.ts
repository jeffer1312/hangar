import { describe, expect, it } from 'vitest';
import {
  API_KEY_FEATURE_PROVIDERS,
  compatibleApiKeys,
  type ApiKeysSnapshot,
} from './apiKeys';

const SNAPSHOT: ApiKeysSnapshot = {
  keys: [
    { id: 'k1', provider: 'openrouter', name: 'OpenRouter', base_url: '', tail: '7K4M', masked: '••••7K4M', usages: ['memory_semantic'], created_at: 1, updated_at: 1 },
    { id: 'k2', provider: 'typesafe', name: 'TypeSafe (Jev)', base_url: '', tail: '3A9E', masked: '••••3A9E', usages: ['jev_main'], created_at: 1, updated_at: 1 },
    { id: 'k3', provider: 'groq', name: 'Groq', base_url: '', tail: '91BC', masked: '••••91BC', usages: ['voice_transcription'], created_at: 1, updated_at: 1 },
    { id: 'k4', provider: 'elevenlabs', name: 'ElevenLabs', base_url: '', tail: '4D2F', masked: '••••4D2F', usages: ['voice_tts'], created_at: 1, updated_at: 1 },
    { id: 'k5', provider: 'anthropic', name: 'Anthropic', base_url: '', tail: '8F10', masked: '••••8F10', usages: ['memory_dream'], created_at: 1, updated_at: 1 },
    { id: 'k6', provider: 'custom', name: 'Gateway', base_url: 'https://llm.local/v1', tail: 'C201', masked: '••••C201', usages: ['voice_briefing'], created_at: 1, updated_at: 1 },
  ],
  bindings: {
    memory_semantic: 'k1',
    memory_dream: 'k5',
    jev_main: 'k2',
    jev_aux: 'k1',
    voice_transcription: 'k3',
    voice_org: 'k1',
    voice_briefing: 'k6',
    voice_tts: 'k4',
  },
  providers: [],
  compatibility: API_KEY_FEATURE_PROVIDERS,
};

describe('compatibleApiKeys', () => {
  it('filtra apenas provedores compatíveis para cada recurso', () => {
    expect(compatibleApiKeys(SNAPSHOT, 'memory_semantic').map((k) => k.id)).toEqual(['k1']);
    expect(compatibleApiKeys(SNAPSHOT, 'memory_dream').map((k) => k.id)).toEqual(['k5']);
    expect(compatibleApiKeys(SNAPSHOT, 'jev_main').map((k) => k.id)).toEqual(['k1', 'k2']);
    expect(compatibleApiKeys(SNAPSHOT, 'jev_aux').map((k) => k.id)).toEqual(['k1', 'k3', 'k6']);
    expect(compatibleApiKeys(SNAPSHOT, 'voice_tts').map((k) => k.id)).toEqual(['k4']);
    expect(compatibleApiKeys(SNAPSHOT, 'voice_transcription').map((k) => k.id)).toEqual(['k1', 'k3', 'k4', 'k6']);
  });
});
