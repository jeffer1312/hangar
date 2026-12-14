import { type ApiKeyEntry, type ApiKeyFeature, type ApiKeyProvider } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

const PROVIDER_LABELS: Record<ApiKeyProvider, () => string> = {
  openrouter: m.api_keys_provider_openrouter,
  openai: m.api_keys_provider_openai,
  anthropic: m.api_keys_provider_anthropic,
  groq: m.api_keys_provider_groq,
  elevenlabs: m.api_keys_provider_elevenlabs,
  typesafe: m.api_keys_provider_typesafe,
  custom: m.api_keys_provider_custom,
};

const FEATURE_LABELS: Record<ApiKeyFeature, () => string> = {
  memory_semantic: m.api_keys_feature_memory_semantic,
  memory_dream: m.api_keys_feature_memory_dream,
  jev_main: m.api_keys_feature_jev_main,
  jev_aux: m.api_keys_feature_jev_aux,
  voice_transcription: m.api_keys_feature_voice_transcription,
  voice_org: m.api_keys_feature_voice_org,
  voice_briefing: m.api_keys_feature_voice_briefing,
  voice_tts: m.api_keys_feature_voice_tts,
};

export const ALL_PROVIDERS: ApiKeyProvider[] = [
  'openrouter',
  'openai',
  'anthropic',
  'groq',
  'elevenlabs',
  'typesafe',
  'custom',
];

export function providerLabel(provider: ApiKeyProvider): string {
  return PROVIDER_LABELS[provider]();
}

export function featureLabel(feature: ApiKeyFeature): string {
  return FEATURE_LABELS[feature]();
}

export function entryOptionLabel(entry: ApiKeyEntry, showProvider: boolean): string {
  const prov = providerLabel(entry.provider);
  const show = showProvider && entry.name.toLowerCase() !== prov.toLowerCase();
  return show ? `${entry.name} · ${prov} (••••${entry.tail})` : `${entry.name} (••••${entry.tail})`;
}

export function entrySubtitle(entry: ApiKeyEntry): string {
  const prov = providerLabel(entry.provider);
  const parts: string[] = [];
  if (entry.name.toLowerCase() !== prov.toLowerCase()) parts.push(prov);
  if (entry.provider === 'custom' && entry.base_url) parts.push(entry.base_url);
  parts.push(`••••${entry.tail}`);
  return parts.join(' · ');
}

export function defaultNameForProvider(keys: ApiKeyEntry[], provider: ApiKeyProvider): string {
  const base = providerLabel(provider);
  const count = keys.filter((k) => k.provider === provider).length;
  return count === 0 ? base : `${base} (${count + 1})`;
}
