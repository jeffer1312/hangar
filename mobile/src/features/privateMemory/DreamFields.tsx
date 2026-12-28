import { parseDreamCap, putDreamConfig, validDreamHour, type DreamConfig, type DreamConfigPatch, type DreamStatus } from '@hangar/core';
import { useEffect, type ReactNode } from 'react';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../../ui/Toast';
import type { Dream } from '../dream/useDream';
import { InputSheet, useSheet } from './MemorySheets';
import { StateRow } from './pageParts';

type Field = 'hour' | 'project_cap_usd' | 'month_cap_usd' | 'rounds_per_night' | 'api_key';

/** Conteúdo que depende da configuração do Sonho: enquanto carrega, ou se falhou, a linha de estado no lugar. O estado
 *  (projetos, gasto) pode faltar: quem depende dele põe `DreamStatusRow` no lugar. */
export function DreamReady({ d, children }: { d: Dream; children: (config: DreamConfig, status: DreamStatus | null) => ReactNode }) {
  if (d.config) {
    return <>
      {/* A máquina que sonha caiu depois de lida: o que vem abaixo é antigo. */}
      {d.outdated ? <StateRow error text={d.outdated} retryLabel={m.lista_tentar_novamente()} onRetry={() => void d.reload()} /> : null}
      {children(d.config, d.status)}
    </>;
  }
  return d.error ? <StateRow error text={d.error} retryLabel={m.lista_tentar_novamente()} onRetry={() => void d.reload()} />
    : <StateRow text={m.comum_carregando()} />;
}

/** O estado do Sonho que ainda não veio: carregando, ou por que falhou. */
export function DreamStatusRow({ d }: { d: Dream }) {
  const error = d.statusError;
  // Sem a configuração relida, o estado nem chega a ser pedido: o motivo já está no aviso acima.
  if (!error && d.outdated) return null;
  return error ? <StateRow error text={error} retryLabel={m.lista_tentar_novamente()} onRetry={() => void d.reload()} />
    : <StateRow text={m.comum_carregando()} />;
}

/** O maior número que o servidor guarda (`u32`). */
const MAX_ROUNDS = 4_294_967_295;

/** Os campos do Sonho que se digitam (horário, tetos, chave): `show` abre a folha do campo, `sheet` é ela. */
export function useDreamFields(d: Dream) {
  const field = useSheet<{ name: Field; machine: string | undefined }>();
  const { dreamer, config } = d;
  const show = (name: Field) => field.show({ name, machine: dreamer?.id });
  // O texto é para a máquina em que a folha abriu: com outra sonhando, a folha fecha em vez de gravar nela.
  const moved = !!field.value && field.value.machine !== dreamer?.id;
  const { gone } = field;
  useEffect(() => { if (moved) gone(); }, [moved, gone]);
  const put = (patch: DreamConfigPatch) => (dreamer ? d.act(() => putDreamConfig(dreamer, patch)) : Promise.resolve(false));
  const save = (name: Field, text: string): Promise<boolean> | boolean => {
    if (name === 'hour') {
      if (!validDreamHour(text.trim())) { toast.erro(m.dream_invalid_hour()); return false; }
      return put({ hour: text.trim() });
    }
    if (name === 'api_key') return text.trim() ? put({ api_key: text.trim() }) : true;
    if (name === 'rounds_per_night') {
      const rounds = text.trim();
      if (rounds && !(/^\d+$/.test(rounds) && Number(rounds) > 0 && Number(rounds) <= MAX_ROUNDS)) { toast.erro(m.dream_invalid_rounds()); return false; }
      return put({ rounds_per_night: rounds ? Number(rounds) : null });
    }
    const value = parseDreamCap(text);
    // Só o teto do mês aceita vazio (sem teto).
    if (value === undefined || (value === null && name === 'project_cap_usd')) { toast.erro(m.dream_invalid_cap()); return false; }
    return put(value !== null && name === 'project_cap_usd' ? { project_cap_usd: value } : { month_cap_usd: value });
  };
  const name = field.value?.name;
  if (!name || moved || !config) return { put, show, sheet: null };
  const title: Record<Field, string> = {
    hour: m.dream_hour(), project_cap_usd: m.mobile_memory_dream_project_cap(), month_cap_usd: m.mobile_memory_dream_month_cap(),
    rounds_per_night: m.mobile_memory_dream_rounds(), api_key: m.dream_key(),
  };
  const value: Record<Field, string> = {
    hour: config.hour, project_cap_usd: String(config.project_cap_usd), month_cap_usd: config.month_cap_usd === null ? '' : String(config.month_cap_usd),
    rounds_per_night: config.rounds_per_night ? String(config.rounds_per_night) : '', api_key: '',
  };
  const sheet = <InputSheet open={field.open} onClose={field.close} onGone={field.gone} title={title[name]}
    hint={name === 'month_cap_usd' ? m.dream_month_cap_hint() : name === 'rounds_per_night' ? m.mobile_memory_dream_rounds_hint() : name === 'api_key' ? m.dream_key_hint() : undefined}
    value={value[name]} placeholder={name === 'api_key' ? config.api_key || undefined : name === 'hour' ? '01:00' : undefined}
    secure={name === 'api_key'} keyboardType={name === 'hour' ? 'numbers-and-punctuation' : name === 'api_key' ? 'default' : name === 'rounds_per_night' ? 'number-pad' : 'decimal-pad'}
    onSave={(text) => save(name, text)} />;
  return { put, show, sheet };
}
