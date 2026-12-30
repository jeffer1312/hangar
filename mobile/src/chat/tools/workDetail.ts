import { createContext } from 'react';
import type { ChatEvent, WorkSummary } from '@hangar/core';

/** Linhas de um trecho por pedido: os resultados de um trecho longo, de uma vez, travariam o aparelho. */
export const WORK_PAGE = 40;

/** As chamadas já buscadas de um trecho que veio resumido do servidor; o estado é o do último pedido. */
export type WorkDetail = { state: 'loading' | 'failed' | 'ready'; events: ChatEvent[] };
export type WorkDetails = Readonly<Record<string, WorkDetail>>;

/** O trecho pode ser contado de novo com outro fim: as duas pontas o identificam. */
export const workKey = (summary: ChatEvent) => `${summary.id}→${summary.work?.to ?? ''}`;

export const workLines = (work: WorkSummary) => work.thoughts + work.read + work.searched + work.edited + work.created + work.ran + work.other;

/** `more`: a parte seguinte de um trecho já aberto. */
export const WorkDetailContext = createContext<{ details: WorkDetails; load: (summary: ChatEvent, more?: boolean) => void }>({ details: {}, load: () => {} });

/** As chamadas que a cauda trouxe cortadas e a pessoa abriu, pelo id. Sem entrada: ainda não pedida, ou já inteira na conversa. */
export type CallLoads = Readonly<Record<string, 'loading' | 'failed'>>;
export const CallLoadContext = createContext<{ loads: CallLoads; load: (use: ChatEvent) => void }>({ loads: {}, load: () => {} });

/** Falta texto desta chamada: ele ficou no servidor. */
export const isCut = (use: ChatEvent, result: ChatEvent | null | undefined) => !!use.lite || !!result?.lite;

/** O resultado de uma chamada que só existe no detalhe de um trecho aberto. */
export function detailResult(details: WorkDetails, toolUseId: string | null | undefined): ChatEvent | null {
  if (!toolUseId) return null;
  for (const detail of Object.values(details)) {
    const found = detail.events.find((ev) => ev.kind === 'tool_result' && ev.tool_use_id === toolUseId);
    if (found) return found;
  }
  return null;
}
