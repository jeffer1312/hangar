import { isAbortError, isNoResponse, isTimeoutError, registrarDiag, relimparDitado, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useDictationOrganizationStore } from './dictationOrganization';
import { dictationStyleStore } from './ditadoEstiloStore';
import type { PiecesHandle } from './livePieces';

// O texto do ditado em pedaços, com sessão (`dictationRun`) ou sem (`useHomeDictation`).

// No React Native o prazo do pedido chega como AbortError, e ninguém mais aborta o da organização.
const organizationTimedOut = (e: unknown) => isTimeoutError(e) || isAbortError(e);
const organizationCause = (e: unknown) => isNoResponse(e) ? m.native_network_error()
  : (e as { code?: unknown } | null)?.code === 'server_starting' ? m.native_server_starting() : e instanceof Error ? e.message : '';

/** Aviso da tela para a organização que falhou; a transcrição continua com quem chama. */
export const organizationIssue = (e: unknown): string => organizationTimedOut(e) ? m.native_dictation_organization_timeout()
  : [m.native_dictation_organization_failed(), organizationCause(e)].filter(Boolean).join(' · ');

// Com o cru em mãos, a organização que falha entrega o cru: voltar ao arquivo inteiro repetiria a transcrição na
// mesma rede que falhou. Devolve o aviso da tela.
function organizationFailed(e: unknown): string {
  const status = (e as { status?: number } | null)?.status;
  // A resposta HTTP pode citar o texto enviado: dela só o status vai ao diário.
  registrarDiag({ evento: 'dictation.organization_failed', nivel: 'aviso',
    codigo: organizationTimedOut(e) ? 'timeout' : String(status ?? 'erro'), detalhe: status === undefined ? organizationCause(e) : undefined });
  return organizationIssue(e);
}

const EMPTY = 'transcription_empty';
export const isEmpty = (e: unknown): boolean => (e as { code?: unknown } | null)?.code === EMPTY;
/** A transcrição voltou sem texto, com o código que o servidor usa. */
export const emptyTranscription = () => Object.assign(new Error(m.composer_transcricao_vazia()), { code: EMPTY });
/** A falha que vale repetir sozinha: sem resposta da rede repetir só dobra a espera, e a gravação sem fala dá o mesmo vazio. */
export const canRepeat = (e: unknown): boolean => !isNoResponse(e) && !isEmpty(e);

/** O cru dos pedaços; nulo = desistiram, e vale o arquivo inteiro. O relimpar exige estilo: sem o da pílula, o salvo no
 *  servidor; antes de lê-lo, o arquivo inteiro deixa o servidor usar o dele. `style` nulo = organização desligada: o cru é o texto. */
export async function joinPieces(server: Server, voice: { estilo?: string }, pieces: PiecesHandle) {
  try {
    const saved = dictationStyleStore(server).getState();
    const off = useDictationOrganizationStore.getState().byServer[server.id] === 'off';
    const style = off ? null : voice.estilo ?? (saved.pronto ? saved.valor : undefined);
    // Antes dos pedaços: esperá-los só para voltar ao arquivo inteiro atrasa o texto.
    if (style === undefined) throw new Error('style_unknown');
    const transcribed = await pieces.result;
    // Para o diário: quando o último pedaço voltou.
    const piecesAt = Date.now();
    const raw = transcribed.raw.trim();
    if (!raw) throw Object.assign(new Error('pieces_empty'), { code: EMPTY });
    return { raw, aviso: transcribed.aviso, style, count: transcribed.count, piecesAt };
  } catch (e) {
    pieces.abort();
    // O pedaço já era a gravação inteira: transcrevê-la de novo daria o mesmo vazio.
    if (pieces.whole && isEmpty(e)) throw emptyTranscription();
    registrarDiag({ evento: 'dictation.pieces_fallback', nivel: 'aviso', codigo: 'pieces_failed', detalhe: e instanceof Error ? e.message : undefined });
    return null;
  }
}

/** Organiza o cru; a falha devolve o próprio cru com o aviso da tela. */
export async function organizeText(server: Server, raw: string, style: string, target?: { session: string }): Promise<{ text: string; applied: string; aviso: string }> {
  try {
    const reply = await relimparDitado(raw, style, server, target);
    const text = reply.text.trim();
    if (!text) throw new Error(m.native_invalid_response());
    return { text, applied: reply.estilo_aplicado ?? style, aviso: reply.aviso ?? '' };
  } catch (e) {
    return { text: raw, applied: 'cru', aviso: organizationFailed(e) };
  }
}

/** Marca no `detalhe` do `dictation.client_timing` do arquivo inteiro depois de os pedaços desistirem. */
export const FALLBACK = 'path=pieces_fallback';
