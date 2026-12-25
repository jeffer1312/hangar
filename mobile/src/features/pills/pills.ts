import * as m from '@hangar/core/src/paraglide/messages';
import { EFFORT_LEVELS, effortLevels, type ModelOption, type StatusFields } from '@hangar/core';

// Escolha otimista da linha do composer: vale até a statusline confirmar (modelo) ou para sempre
// (nível, que não tem leitura de volta confiável).
export type Chosen = { model?: string | null; effort?: string | null };

// rótulo que a pílula mostra: escolhido otimista prevalece sobre o que veio da statusline
export function pillLabels(
  f: StatusFields | null,
  chosen: { model?: string | null; effort?: string | null },
): { model: string | null; effort: string | null } {
  return {
    model: chosen.model ?? f?.model ?? null,
    effort: chosen.effort ?? f?.effort ?? null,
  };
}

// quando a statusline confirma o que foi escolhido (substring), solta o otimista
// porte de Composer.svelte:571-577 — só o modelo tem read-back confiável, esforço é write-only
export function reconcileChosen(
  f: StatusFields | null,
  chosen: { model?: string | null; effort?: string | null },
): { model?: string | null; effort?: string | null } {
  if (!f?.model || !chosen.model) return chosen;
  // Pela primeira palavra: a lista diz "Opus 5.5·1M" e a statusline, "Opus5.5·1M".
  const word = chosen.model.toLowerCase().split(/[\s·[(]/)[0];
  if (word && f.model.toLowerCase().includes(word)) {
    return { ...chosen, model: null };
  }
  return chosen;
}

// Palpite pelo nome, para quando o servidor não diz os níveis do modelo.
export function semEsforco(model: string | null | undefined): boolean {
  return !!model && model.toLowerCase().includes('haiku');
}

/** Níveis do Claude numa sessão aberta: `levels` são os que o catálogo dá ao modelo; sem eles, o palpite pelo nome.
 *  `ultracode` só existe no `/effort` do terminal, nos modelos que chegam ao xhigh. */
export function claudeEfforts(model: string | null | undefined, levels?: readonly string[], headless = false): string[] {
  const known = levels ?? (semEsforco(model) ? [] : model?.toLowerCase().includes('sonnet') ? ['low', 'medium', 'high', 'max'] : EFFORT_LEVELS.claude);
  return known.includes('xhigh') && !headless ? [...known, 'ultracode'] : [...known];
}

/** Níveis do modelo escolhido fora de uma sessão aberta: conversa nova e troca de agente. */
export function modelEfforts(provider: string, models: readonly ModelOption[], model: string): readonly string[] {
  return provider === 'claude' && semEsforco(model) && !models.find((it) => it.id === model)?.efforts ? [] : effortLevels(provider, models, model);
}

export function effortLabel(level: string): string {
  switch (level.toLowerCase()) {
    case 'none': return m.reasoning_level_none();
    case 'minimal': return m.reasoning_level_minimal();
    case 'low': return m.reasoning_level_low();
    case 'medium': return m.reasoning_level_medium();
    case 'high': return m.reasoning_level_high();
    case 'xhigh': return m.reasoning_level_xhigh();
    case 'max': return m.reasoning_level_max();
    case 'ultra': return m.reasoning_level_ultra();
    default: return level.charAt(0).toUpperCase() + level.slice(1);
  }
}

/** A chave que liga a linha tocada ao modelo aplicado. */
export const modelItemKey = (item: { id?: string; hint?: string; label: string }) => item.id ?? item.hint ?? item.label;
