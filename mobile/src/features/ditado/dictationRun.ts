import {
  fileAuthHeader, isAbortError, isNoResponse, isTimeoutError, registrarDiag, relimparDitado, transcribeUploadedForServer,
  uploadFileForServer, uploadUrlNative, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { failureCode, recordTiming, stageClock } from './clientTiming';
import { chatStore } from '../../stores/chat';
import {
  applyOrganizedDictation, attachDictationPath, finishDictation, keepDictationAudio, readDictation, readDraft, setDictationAudioSaving,
  setDictationInFlight, setDictationOrganizing, writeDictation,
  type ConversationDraft,
  type DictationDraft,
  type DraftAttachment,
} from '../../stores/drafts';
import { removeDraftAttachment } from '../../chat/draftAttachments';
import { useDictationOrganizationStore } from './dictationOrganization';
import { dictationStyleStore } from './ditadoEstiloStore';
import type { PiecesHandle } from './livePieces';

// `file`: gravação nova, sobe antes de transcrever; com `pieces`, o texto vem dos pedaços transcritos
// durante a fala e o arquivo sobe depois dele. `arquivo`: nome solto na pasta da conversa, ou o
// `path` absoluto guardado (alcança o áudio de antes de um /clear; o convidado não pode usá-lo).
export type DictationSource = { file: File; pieces?: PiecesHandle | null } | { arquivo: string };

export interface DictationOutcome {
  completed: ReturnType<typeof finishDictation>;
  text: string;
  raw: string;
  aviso: string;
  path: string;
  applied?: string;
  /** Ditado em pedaços com organização: `text` é o cru, já entregue, e o organizado chega depois. Nunca rejeita. */
  organized?: Promise<DictationOrganized>;
  /** Ditado em pedaços: a subida do arquivo inteiro, que começa depois do organizado. Rejeita com a falha dela. */
  saved?: Promise<void>;
}

export interface DictationOrganized {
  text: string;
  applied: string;
  aviso: string;
  /** O que falta mostrar: vazio quando o aviso ficou com o ditado guardado ou o ditado já saiu. */
  notice: string;
  /** O rascunho que recebeu o organizado, se o ditado está nele. */
  draft: ConversationDraft | null;
}

function dropLocalCopy(uri: string): void {
  try { removeDraftAttachment(uri); } catch { /* só um arquivo órfão na pasta do app */ }
}

const issueOf = (e: unknown) => {
  const detail = e instanceof Error ? e.message : m.composer_falha_transcricao();
  return /^(501|503):/.test(detail) ? `${m.composer_ditado_indisponivel()}: ${detail}` : detail;
};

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

// O cru dos pedaços. O relimpar exige estilo: sem o da pílula, o salvo no servidor; antes de lê-lo, o arquivo inteiro
// deixa o servidor usar o dele. `style` nulo = organização desligada: o cru é o texto.
async function joinPieces(server: Server, voice: DictationDraft, pieces: PiecesHandle) {
  const saved = dictationStyleStore(server).getState();
  const off = useDictationOrganizationStore.getState().byServer[server.id] === 'off';
  const style = off ? null : voice.estilo ?? (saved.pronto ? saved.valor : undefined);
  // Antes dos pedaços: esperá-los só para voltar ao arquivo inteiro atrasa o texto.
  if (style === undefined) throw new Error('style_unknown');
  const transcribed = await pieces.result;
  // Para o diário: quando o último pedaço voltou.
  const piecesAt = Date.now();
  const raw = transcribed.raw.trim();
  if (!raw) throw Object.assign(new Error('pieces_empty'), { code: 'transcription_empty' });
  return { raw, aviso: transcribed.aviso, style, count: transcribed.count, piecesAt };
}

// Organiza o cru já entregue e troca um pelo outro onde o ditado estiver: guardado, no rascunho ou em lugar nenhum.
async function organizeRaw(server: Server, serverId: string, name: string, id: string, raw: string, style: string): Promise<DictationOrganized> {
  let result = { text: raw, applied: 'cru', aviso: '' };
  try {
    const reply = await relimparDitado(raw, style, server, { session: name });
    const text = reply.text.trim();
    if (!text) throw new Error(m.native_invalid_response());
    result = { text, applied: reply.estilo_aplicado ?? style, aviso: reply.aviso ?? '' };
  } catch (e) {
    result.aviso = organizationFailed(e);
  }
  let draft: ConversationDraft | null = null;
  let notice = '';
  try {
    const before = readDraft(serverId, name)?.text;
    draft = applyOrganizedDictation(serverId, name, id, { text: result.text, applied: result.applied, issue: result.aviso });
    if (draft) {
      notice = result.aviso;
      const { text } = draft;
      // Com uma mensagem da fila em edição, o texto que volta ao campo é o que ela guardou ao abrir.
      chatStore(serverId, name).use.setState((s) => (s.queueEdit && s.queueEdit.savedDraft === before
        ? { queueEdit: { ...s.queueEdit, savedDraft: text } } : {}));
    }
  } catch (e) {
    notice = e instanceof Error ? e.message : m.draft_write_error();
    registrarDiag({ evento: 'dictation.organization_failed', nivel: 'erro', codigo: 'organized_not_stored', detalhe: notice });
  }
  setDictationOrganizing(id, false);
  notify(serverId, name);
  return { ...result, notice, draft };
}

/** Marca no `detalhe` do `dictation.client_timing` do caminho de hoje depois de os pedaços desistirem. */
const FALLBACK = 'path=pieces_fallback';

// `lost`: o ditado sumiu do armazenamento e a repetição fica só na tela; `storageIssue`: guardar a falha falhou.
export class DictationError extends Error {
  constructor(message: string, readonly lost: boolean, readonly storageIssue: string) {
    super(message);
  }
}

// O nome que o servidor deu ao áudio na pasta da conversa: `?arquivo=` e a rota de anexos pedem só ele.
export const uploadName = (path: string) => path.split(/[\\/]/).pop() || path;

// Cópia local enquanto existe; depois, o arquivo na pasta atual da conversa (áudio de antes de um
// /clear não está lá: o player mostra o erro de carregar).
export function dictationAudio(server: Server | undefined, name: string, audio: DraftAttachment | null,
  serverPath?: string | null): { uri: string; headers?: Record<string, string>; name: string } | null {
  if (audio) return { uri: audio.uri, name: audio.name };
  if (!server || !serverPath) return null;
  const file = uploadName(serverPath);
  return { uri: uploadUrlNative(name, file, server), headers: fileAuthHeader(server), name: file };
}

// Outra montagem da conversa relê o ditado guardado quando o draftUpdate muda.
function notify(serverId: string, name: string): void {
  chatStore(serverId, name).use.setState((s) => ({ draftUpdate: s.draftUpdate + 1 }));
}

/**
 * Ditado preso à conversa de origem, fora do ciclo de vida do Composer: trocar de conversa no meio
 * não descarta o resultado. Quem chama já gravou `voice`. `check` roda antes da rede; `isActive`, na
 * chegada, decide se o texto entra no campo aberto ou fica `ready` para a montagem. `stoppedAt` e
 * `fileAt`: a parada da gravação nova (toque, silêncio, teto ou tela escondida, em `voice.motivo`) e o arquivo
 * pronto no gravador, para medir cada etapa.
 */
export async function runDictation(server: Server, serverId: string, name: string, voice: DictationDraft,
  source: DictationSource, opts: { isActive: () => boolean; check?: () => void; stoppedAt?: number; fileAt?: number }): Promise<DictationOutcome> {
  const clock = stageClock();
  setDictationInFlight(serverId, name, voice.id, true);
  notify(serverId, name);
  const pieces = 'file' in source ? source.pieces : null;
  let fellBack = false;
  try {
    try {
      opts.check?.();
    } catch (e) {
      pieces?.abort();
      throw e;
    }
    let arquivo: string;
    let uploaded = '';
    if ('file' in source) {
      // Sobe e guarda o caminho antes de transcrever: transcrição que cai não custa outra cópia.
      const { file } = source;
      const startUpload = () => uploadFileForServer(server, name, file, { audioOnly: true }).then(({ path }) => {
        const pending = readDictation(serverId, name);
        if (pending?.id === voice.id) writeDictation(serverId, name, { ...pending, serverPath: path });
        return path;
      });
      if (pieces) {
        // `transcribe`: a espera do último pedaço e a organização; a subida vem depois da medida.
        clock.enter('transcribe');
        const joined = await joinPieces(server, voice, pieces).catch((e: unknown) => {
          pieces.abort();
          // O pedaço já era a gravação inteira: transcrevê-la de novo daria o mesmo vazio.
          if (pieces.whole && (e as { code?: unknown } | null)?.code === 'transcription_empty') throw new Error(m.composer_transcricao_vazia());
          registrarDiag({ evento: 'dictation.pieces_fallback', nivel: 'aviso', codigo: 'pieces_failed',
            detalhe: e instanceof Error ? e.message : undefined });
          return null;
        });
        if (joined) {
          const { raw, aviso, style, count, piecesAt } = joined;
          // Antes da entrega: quem insere o ditado na volta à tela não pode soltar a cópia que ainda vai subir.
          setDictationAudioSaving(voice.id, true);
          setDictationOrganizing(voice.id, style !== null);
          clock.enter('finish');
          const completed = finishDictation(serverId, name, voice.id, { text: raw, raw, issue: aviso, applied: 'cru' }, opts.isActive());
          const rawAt = Date.now();
          const record = (warned: boolean, organizeMs: number) => {
            if (opts.stoppedAt === undefined) return;
            recordTiming(server, { stoppedAt: opts.stoppedAt, fileAt: opts.fileAt }, clock, voice.motivo, undefined, warned,
              `path=pieces pieces=${count} last_piece_wait_ms=${piecesAt - opts.stoppedAt} raw_ms=${rawAt - opts.stoppedAt} organize_ms=${organizeMs}`);
          };
          let final = { text: raw, applied: 'cru' };
          let organized: Promise<DictationOrganized> | undefined;
          if (style === null) record(!!aviso, 0);
          else {
            clock.enter('transcribe');
            organized = organizeRaw(server, serverId, name, voice.id, raw, style).then((result) => {
              final = { text: result.text, applied: result.applied };
              record(!!(aviso || result.aviso), Date.now() - rawAt);
              return result;
            });
          }
          // Só depois do organizado: em rede fraca o arquivo inteiro tomava a banda do último pedaço e do pedido da organização.
          const saved = Promise.resolve(organized).then(startUpload).finally(() => setDictationAudioSaving(voice.id, false)).then(
            (path) => {
              if (!attachDictationPath(serverId, name, voice.id, path)) {
                registrarDiag({ evento: 'dictation.audio_unattached', nivel: 'aviso', codigo: 'dictation_already_left' });
              }
              // A cópia local sai quando nenhum ditado guardado a toca mais; o áudio está no servidor.
              if (voice.audio && readDictation(serverId, name)?.id !== voice.id) dropLocalCopy(voice.audio.uri);
              notify(serverId, name);
            },
            (e: unknown) => {
              const issue = issueOf(e);
              registrarDiag({ evento: 'dictation.upload_failed', nivel: 'erro', codigo: 'pieces_upload_failed', detalhe: issue });
              // Sem o arquivo no servidor, a cópia local é o único áudio: fica com o ditado enquanto ele existir.
              let kept = true;
              try {
                kept = keepDictationAudio(serverId, name, { ...voice, ...final, raw, issue: '' }, issue);
              } catch (storageError) {
                // Sem conseguir guardar, a cópia fica no disco: apagar seria perder o áudio.
                registrarDiag({ evento: 'dictation.audio_unattached', nivel: 'erro', codigo: 'dictation_audio_not_stored',
                  detalhe: storageError instanceof Error ? storageError.message : undefined });
              }
              if (!kept) {
                registrarDiag({ evento: 'dictation.audio_unattached', nivel: 'aviso', codigo: 'dictation_already_left' });
                if (voice.audio) dropLocalCopy(voice.audio.uri);
              }
              notify(serverId, name);
              throw new Error(issue);
            },
          );
          // Quem chama escuta a mesma promessa; isto só evita a rejeição solta se ninguém escutar.
          saved.catch(() => {});
          return { completed, text: raw, raw, aviso, path: '', applied: 'cru', organized, saved };
        }
        fellBack = true;
      }
      clock.enter('upload');
      uploaded = await startUpload();
      clock.enter('save');
      arquivo = uploadName(uploaded);
    } else {
      arquivo = source.arquivo;
    }
    clock.enter('transcribe');
    const res = await transcribeUploadedForServer(server, name, arquivo, { limpar: true, estilo: voice.estilo });
    const text = res.text.trim();
    if (!text) throw new Error(m.composer_transcricao_vazia());
    const raw = res.raw?.trim() ?? '';
    const aviso = res.aviso ?? '';
    // O nome solto do "de novo" não é caminho: sem `path` na resposta, fica o guardado.
    const path = res.path || uploaded || voice.serverPath || arquivo;
    const applied = res.estilo_aplicado ?? voice.estilo;
    clock.enter('finish');
    const completed = finishDictation(serverId, name, voice.id,
      { text, raw, issue: aviso, serverPath: path, applied }, opts.isActive());
    if (opts.stoppedAt !== undefined) {
      recordTiming(server, { stoppedAt: opts.stoppedAt, fileAt: opts.fileAt }, clock, voice.motivo, undefined, !!aviso,
        fellBack ? FALLBACK : undefined);
    }
    return { completed, text, raw, aviso, path, applied };
  } catch (e) {
    setDictationAudioSaving(voice.id, false);
    setDictationOrganizing(voice.id, false);
    const detail = e instanceof Error ? e.message : m.composer_falha_transcricao();
    if (opts.stoppedAt !== undefined) {
      // Na etapa `check` só há a conferência de quem chama: a recusa dela é prevista.
      const refused = clock.stage === 'check';
      recordTiming(server, { stoppedAt: opts.stoppedAt, fileAt: opts.fileAt }, clock, voice.motivo,
        refused ? { code: 'interrupted', expected: true } : { code: failureCode(detail) }, false, fellBack ? FALLBACK : undefined);
    }
    const issue = issueOf(e);
    let lost = false;
    let storageIssue = '';
    try {
      const latest = readDictation(serverId, name);
      lost = !latest;
      if (latest?.id === voice.id) {
        writeDictation(serverId, name, { ...latest, status: latest.text ? 'ready' : 'failed', issue });
      }
    } catch (storageError) {
      storageIssue = storageError instanceof Error ? storageError.message : m.draft_write_error();
    }
    throw new DictationError(issue, lost, storageIssue);
  } finally {
    setDictationInFlight(serverId, name, voice.id, false);
    notify(serverId, name);
  }
}

/**
 * Galeria: transcreve de novo um áudio que já está no servidor, para o ditado da conversa. Valida e
 * grava antes de devolver a promessa, para a galeria mostrar a recusa em vez de voltar.
 */
export function dictateUpload(server: Server, serverId: string, name: string, transcript: string | null,
  filename: string, estilo?: string): Promise<DictationOutcome> {
  const current = readDictation(serverId, name);
  if (current?.status === 'pending') throw new Error(m.composer_aguarde_transcricao());
  if (current?.status === 'applied') throw new Error(m.composer_ditado_aplicado());
  if (current?.status === 'ready') throw new Error(m.composer_ditado_recuperavel({ text: current.text.slice(0, 80) }));
  // Falha antes de subir: a cópia local é a única gravação, e substituir o ditado a apagaria.
  if (current?.audio && !current.serverPath) throw new Error(m.composer_ditado_so_no_aparelho());
  const draft = readDraft(serverId, name);
  const voice: DictationDraft = {
    version: 1, id: `${Date.now()}-${Math.random().toString(36).slice(2)}`, audio: null, serverPath: filename,
    transcript, draftRevision: draft?.revision ?? 0, before: draft?.text.trim() ?? '', motivo: 'botao', estilo,
    status: 'pending', text: '', raw: '', issue: '',
  };
  writeDictation(serverId, name, voice);
  // O ditado com falha que este substitui já subiu (`serverPath`): a cópia local sobra.
  if (current?.audio) {
    try { removeDraftAttachment(current.audio.uri); } catch { /* só um arquivo órfão na pasta do app */ }
  }
  return runDictation(server, serverId, name, voice, { arquivo: filename }, { isActive: () => false });
}
