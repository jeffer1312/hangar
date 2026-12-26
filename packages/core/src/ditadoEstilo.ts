import * as m from './paraglide/messages.js';
import { getConfig, getConfigForServer, type CampoConfig } from './api';
import type { Server } from './servers';

export type EstiloDitado = 'limpar' | 'prosa' | 'briefing';

export function estilosDitado(): { valor: EstiloDitado; rotulo: string; hint: string }[] {
  return [
    { valor: 'limpar', rotulo: m.ditado_estilo_limpar(), hint: m.ditado_estilo_limpar_hint() },
    { valor: 'prosa', rotulo: m.ditado_estilo_prosa(), hint: m.ditado_estilo_prosa_hint() },
    { valor: 'briefing', rotulo: m.ditado_estilo_briefing(), hint: m.ditado_estilo_briefing_hint() },
  ];
}

export function ehEstilo(v: unknown): v is EstiloDitado {
  return v === 'limpar' || v === 'prosa' || v === 'briefing';
}

/** 'off' = o servidor devolve o texto cru em todo estilo, então escolher estilo não faz nada.
 *  'unknown' = servidor anterior ao campo ou leitura que falhou: a tela segue como sempre. */
export type DictationOrganization = 'on' | 'off' | 'unknown';

/** Mesma leitura do Rust (`OrganizationMode::saved`): só `harness` e `external_api` organizam. */
export function dictationOrganizationOf(
  campos: Record<string, Pick<CampoConfig, 'valor'> | undefined> | undefined,
): DictationOrganization {
  const campo = campos?.dictation_organization_mode;
  if (!campo) return 'unknown';
  if (campo.valor === 'harness' || campo.valor === 'external_api') return 'on';
  // Modo que este cliente não conhece (servidor mais novo) não pode virar "desligado".
  return campo.valor === 'none' || campo.valor === '' || campo.valor == null ? 'off' : 'unknown';
}

/** O maior teto que o servidor aceita, em minutos. */
export const DICTATION_MAX_MINUTES = 30;
/** O que o "+5 min" do último minuto acrescenta. */
export const DICTATION_EXTRA_MINUTES = 5;

/** Tempos oferecidos durante a gravação: menos os que a parariam na hora. */
export const dictationLimitOptions = (elapsedMs: number): number[] => [5, 10, 15, 20, 30].filter((n) => n * 60_000 > elapsedMs);

/** Teto da gravação do ditado (`dictation_max_minutes`, guardado no servidor): 0, vazio ou servidor
 *  anterior ao campo = 5 min; nunca acima de 30, o mesmo limite do servidor. */
export function dictationCeilingMs(
  campos: Record<string, Pick<CampoConfig, 'valor'> | undefined> | undefined,
): number {
  const n = Number(campos?.dictation_max_minutes?.valor);
  return (Number.isFinite(n) && n > 0 ? Math.min(Math.floor(n), DICTATION_MAX_MINUTES) : 5) * 60_000;
}

/** O modo é da máquina da sessão: `s` nulo lê o servidor ativo. */
export async function fetchDictationOrganization(s: Server | null | undefined): Promise<DictationOrganization> {
  try {
    const cfg = await (s ? getConfigForServer(s) : getConfig());
    return dictationOrganizationOf(cfg.campos);
  } catch {
    return 'unknown';
  }
}
