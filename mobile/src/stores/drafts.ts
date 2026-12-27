import { z } from 'zod';
import { appendDictation, editDictationSegments, removeDictationText, replaceDictationText, shiftDictationSegment, type DictationSegment } from '@hangar/core/src/dictationSegments';
import { chatScreen, dictationAttachment, forgetDictations, savePending, usePendingDictations, waitingDictations } from './pendingDictations';
import { prefs } from './prefs';
import * as m from '@hangar/core/src/paraglide/messages';

const attachmentSchema = z.object({
  uri: z.string().min(1),
  name: z.string().min(1),
  mime: z.string().min(1),
  kind: z.enum(['image', 'file']),
  // Fala que não virou texto: a mensagem pede à sessão que transcreva o arquivo.
  voiceId: z.string().min(1).optional(),
  durationMs: z.number().nonnegative().optional(),
  uploadedPath: z.string().min(1).optional(),
  uploadedFor: z.object({
    serverId: z.string().min(1),
    name: z.string().min(1),
    transcript: z.string().min(1).nullable(),
  }).optional(),
  // Vídeo: com o id, quadros e fala ainda estão sendo feitos no servidor; sem ele, já chegaram.
  uploadedMediaId: z.string().min(1).optional(),
  uploadedFrames: z.array(z.string().min(1)).optional(),
  uploadedSpeech: z.string().optional(),
});

// Rascunho gravado antes da lista tinha `attachment` (um só ou null): vira a lista na leitura.
const legacyAttachment = (raw: unknown) => {
  if (raw === null || typeof raw !== 'object' || 'attachments' in raw || !('attachment' in raw)) return raw;
  const { attachment, ...rest } = raw as { attachment: unknown };
  return { ...rest, attachments: attachment ? [attachment] : [] };
};

const textSpan = { start: z.number().int().nonnegative(), end: z.number().int().nonnegative() };

const spansSchema = z.object({
  text: z.string(),
  list: z.array(z.object({ ...textSpan, id: z.string().min(1), typed: z.array(z.object(textSpan)), joined: z.boolean() })),
});

// O que um campo guarda dos ditados que estão nele, ao lado do texto.
const dictatedFields = {
  // `uri`: a fala da nova conversa, que só existe no aparelho; as outras estão no servidor.
  recordings: z.array(z.object({ id: z.string().min(1), serverPath: z.string().min(1).optional(), uri: z.string().min(1).optional() })).optional(),
  // Que parte do campo veio de cada ditado. `text` é o campo a que as posições se referem: gravado por quem só troca o
  // texto, o rascunho deixa de localizar os trechos em vez de apontar para o lugar errado.
  spans: spansSchema.optional(),
  // O resto do que a linha de áudios mostra de cada ditado; `versions` guarda o texto por versão, e `applied` é a do campo.
  dictations: z.array(z.object({
    id: z.string().min(1), number: z.number().int().positive(), durationMs: z.number().nonnegative().optional(),
    raw: z.string(), applied: z.string(), versions: z.record(z.string(), z.string()),
    // Por que a organização deste ditado falhou, com o cru já no campo.
    issue: z.string().optional(),
  })).optional(),
};
export const dictatedSchema = z.object(dictatedFields);
export type Dictations = z.infer<typeof dictatedSchema>;

const draftSchema = z.preprocess(legacyAttachment, z.object({
  version: z.literal(1),
  text: z.string(),
  revision: z.number().int().nonnegative(),
  transcript: z.string().min(1).nullable(),
  // Vida da sessão que escreveu (`lifecycle_id`): o nome reaproveitado por outra sessão, mesmo sem transcript, não herda.
  life: z.string().min(1).optional(),
  dictationId: z.string().min(1).optional(),
  ...dictatedFields,
  attachments: z.array(attachmentSchema),
  submission: z.object({
    text: z.string(),
    draftRevision: z.number().int().nonnegative(),
    status: z.enum(['sending', 'unknown', 'rejected']),
    // Relógio do envio (ms): só mensagem da conversa posterior a ele confirma um envio incerto.
    startedAt: z.number().optional(),
    // Mensagens iguais que a conversa já tinha: nunca confirmam este envio.
    seenIds: z.array(z.string()).optional(),
    // seenIds cobre tudo o que a conversa tinha (histórico carregado, nenhum igual a caminho): fala sem horário confirma.
    untimed: z.boolean().optional(),
    // Áudios que saíram do campo com este envio, inclusive o que ainda subia: a falha os devolve, a confirmação os tira de novo.
    recordingIds: z.array(z.string()).optional(),
    // Desses, os que só existem no aparelho: o app encerrado no meio do envio ainda acha o arquivo.
    held: dictatedSchema.optional(),
    // Texto que saiu do campo: sem citações nem anexos, é ele que a falha devolve ao campo.
    typed: z.string().optional(),
    // Trechos dos ditados em `typed`: com o campo já mexido, é o Recuperar que os devolve.
    spans: spansSchema.optional(),
  }).nullable(),
}));

// Separado do anexo escolhido: transcrição tardia não substitui foto nem snapshot de envio.
const dictationSchema = z.object({
  version: z.literal(1),
  id: z.string().min(1),
  // null: ditado pedido pela galeria, sem cópia local; o áudio está só no servidor.
  audio: attachmentSchema.nullable(),
  // Caminho do áudio no servidor, gravado antes da transcrição: o "de novo" não sobe outra cópia.
  serverPath: z.string().min(1).optional(),
  // Estilo que o servidor aplicou (`estilo_aplicado`), para a barra marcar a versão certa.
  applied: z.string().optional(),
  transcript: z.string().min(1).nullable(),
  draftRevision: z.number().int().nonnegative(),
  before: z.string(),
  motivo: z.enum(['silencio', 'botao', 'teto', 'escondeu']),
  estilo: z.string().optional(),
  durationMs: z.number().nonnegative().optional(),
  status: z.enum(['pending', 'ready', 'failed', 'applied']),
  text: z.string(),
  raw: z.string(),
  issue: z.string(),
  // Sem transcript, é a vida que diz de quem é o ditado guardado no nome que a sessão tinha.
  life: z.string().min(1).optional(),
  // A transcrição não achou fala: o áudio não vira anexo sozinho.
  silent: z.boolean().optional(),
});

export type DraftAttachment = z.infer<typeof attachmentSchema>;
export type ConversationDraft = z.infer<typeof draftSchema>;
export type DictationDraft = z.infer<typeof dictationSchema>;
/** Um campo de mensagem com os ditados dele: o rascunho de uma conversa ou a nova conversa. */
export type DictatedText = Dictations & { text: string };
export type UploadTarget = NonNullable<DraftAttachment['uploadedFor']>;

// Upload feito antes de a sessão ter transcript ainda é dela; transcript diferente é sessão recriada.
function uploadedFor(attachment: DraftAttachment, target: UploadTarget): string | null {
  const done = attachment.uploadedFor;
  if (!attachment.uploadedPath || !done || done.serverId !== target.serverId || done.name !== target.name) return null;
  return done.transcript === null || done.transcript === target.transcript ? attachment.uploadedPath : null;
}

/** Caminho de um upload pronto para ir na mensagem; vídeo com quadros e fala pendentes ainda não está. */
export function reusableUploadPath(attachment: DraftAttachment, target: UploadTarget): string | null {
  return attachment.uploadedMediaId ? null : uploadedFor(attachment, target);
}

/** Vídeo já subido para esta sessão cujos quadros e fala ainda não chegaram: retoma só a espera. */
export function pendingMediaUpload(attachment: DraftAttachment, target: UploadTarget): { path: string; mediaId: string } | null {
  const path = uploadedFor(attachment, target);
  return path && attachment.uploadedMediaId ? { path, mediaId: attachment.uploadedMediaId } : null;
}

export function withoutUpload(attachment: DraftAttachment): DraftAttachment {
  const { uri, name, mime, kind, voiceId, durationMs } = attachment;
  return { uri, name, mime, kind, ...(voiceId ? { voiceId, durationMs } : {}) };
}

const keyOf = (serverId: string, name: string) => `draft.v1:${serverId}::${name}`;
// Rascunho da sessão anterior de mesmo nome, guardado antes de a sessão recriada gravar na chave principal.
const recoverableKeyOf = (serverId: string, name: string) => `draft.v1.recoverable:${serverId}::${name}`;

export const readDraft = (serverId: string, name: string) => readAt(keyOf(serverId, name));
export const writeDraft = (serverId: string, name: string, value: ConversationDraft) => writeAt(keyOf(serverId, name), value);
export const clearDraft = (serverId: string, name: string) => clearAt(keyOf(serverId, name));

const NO_SEGMENTS: DictationSegment[] = [];
/** Os trechos dos ditados no texto deste rascunho; vazio quando não dá para localizá-los com certeza. */
export const segmentsOf = (draft: Pick<ConversationDraft, 'text' | 'spans'> | null | undefined): DictationSegment[] =>
  (draft?.spans && draft.spans.text === draft.text ? draft.spans.list : NO_SEGMENTS);
export const spansFor = (text: string, list: DictationSegment[]): Pick<ConversationDraft, 'spans'> => ({ spans: list.length ? { text, list } : undefined });

/** O trecho deste ditado e o que se sabe dele, se ninguém mexeu nele. */
export function intactDictation(draft: DictatedText | null, id: string) {
  const segment = segmentsOf(draft).find((s) => s.id === id);
  const info = draft?.dictations?.find((d) => d.id === id);
  return segment && info && !segment.typed.length && draft!.text.slice(segment.start, segment.end) === info.versions[info.applied]
    ? { segment, info } : null;
}

/** Põe outra versão do ditado no lugar da atual. Com o trecho editado o campo fica como está, e a versão só entra no menu. */
export function withDictationVersion<D extends DictatedText>(draft: D, id: string, applied: string, text: string, issue?: string): D {
  const intact = intactDictation(draft, id);
  const field = intact && replaceDictationText(draft.text, segmentsOf(draft), id, text);
  return { ...draft, ...(field ? { text: field.text, ...spansFor(field.text, field.segments) } : {}),
    dictations: draft.dictations?.map((d) => (d.id === id
      ? { ...d, ...(field ? { applied } : {}), versions: { ...d.versions, [applied]: text }, issue: issue || undefined } : d)) };
}

/** O mesmo ponto do texto depois de o cru dar lugar ao organizado; dentro do trecho trocado, o fim dele. */
export function placeAfterSwap(at: number, before: ConversationDraft, after: ConversationDraft): number {
  const old = segmentsOf(before).filter((s) => s.start < at).pop();
  const now = old && segmentsOf(after).find((s) => s.id === old.id);
  if (!now) return at;
  if (at >= old.end) return now.end + at - old.end;
  return before.text.slice(old.start, old.end) === after.text.slice(now.start, now.end) ? now.start + at - old.start : now.end;
}

type Dictated = Pick<ConversationDraft, 'recordings' | 'dictations'>;
/** Número do ditado na mensagem; rascunho de antes dele conta pela ordem dos áudios. */
export const dictationNumber = (draft: Dictated, id: string): number =>
  draft.dictations?.find((d) => d.id === id)?.number ?? (draft.recordings ?? []).findIndex((r) => r.id === id) + 1;
const lastNumber = (draft: Dictated): number =>
  Math.max(0, ...(draft.dictations ?? []).map((d) => d.number), ...(draft.recordings ?? []).map((r) => dictationNumber(draft, r.id)));

/** Dois rascunhos viram um: os ditados do segundo continuam a numeração do primeiro. */
export const mergeDictations = (a: Dictated, b: Dictated): ConversationDraft['dictations'] => {
  const added = (b.dictations ?? []).filter((d) => !a.dictations?.some((existing) => existing.id === d.id));
  return a.dictations || added.length ? [...(a.dictations ?? []), ...added.map((d) => ({ ...d, number: d.number + lastNumber(a) }))] : undefined;
};

/** Trechos do texto que junta `a` e, no fim, `b`. */
export function joinedSegments(a: ConversationDraft | null, b: Pick<ConversationDraft, 'text' | 'spans'>, joined: string): DictationSegment[] {
  const at = joined.length - b.text.length;
  return [...editDictationSegments(a?.text ?? '', joined, segmentsOf(a)),
    ...(joined.endsWith(b.text) ? segmentsOf(b).map((segment) => shiftDictationSegment(segment, at)) : [])];
}

/** Trechos do campo depois de o Recuperar juntar a ele o texto do envio; ditado já tirado ou ainda no campo não volta. */
export function recoveredSegments(latest: ConversationDraft, sent: string, joined: string): DictationSegment[] {
  const here = segmentsOf(latest);
  const list = segmentsOf({ text: sent, spans: latest.submission?.spans }).filter((segment) =>
    latest.dictations?.some((d) => d.id === segment.id) && !here.some((s) => s.id === segment.id));
  return joinedSegments(latest, { text: sent, ...spansFor(sent, list) }, joined);
}

/** O campo depois de a pessoa mexer no texto: os trechos dos ditados seguem a edição. */
export const editedDictated = <D extends DictatedText>(draft: D, text: string): D =>
  ({ ...draft, text, ...spansFor(text, editDictationSegments(draft.text, text, segmentsOf(draft))) });

/** Põe um ditado no fim do campo. */
export function withDictation<D extends DictatedText>(draft: D,
  voice: { id: string; text: string; raw: string; applied: string; durationMs?: number }): D {
  const field = appendDictation(draft.text, segmentsOf(draft), voice.text, { id: voice.id });
  const alive = new Set([...field.segments, ...(draft.recordings ?? [])].map((x) => x.id));
  const kept = (draft.dictations ?? []).filter((d) => alive.has(d.id) && d.id !== voice.id);
  const raw = voice.raw.trim();
  return { ...draft, text: field.text, ...spansFor(field.text, field.segments),
    dictations: [...kept, { id: voice.id, number: lastNumber({ recordings: draft.recordings, dictations: kept }) + 1, durationMs: voice.durationMs,
      raw, applied: voice.applied, versions: { ...(raw ? { cru: raw } : {}), [voice.applied]: voice.text } }] };
}

/** `withText`: sai também do campo o que veio da fala; sem ele, o texto fica como digitado. */
export function withoutDictation<D extends DictatedText>(draft: D, id: string, withText: boolean): D {
  const segments = segmentsOf(draft);
  const field = withText ? removeDictationText(draft.text, segments, id)
    : { text: draft.text, segments: segments.filter((segment) => segment.id !== id) };
  return { ...draft, text: field.text, ...spansFor(field.text, field.segments),
    recordings: draft.recordings?.filter((recording) => recording.id !== id),
    dictations: draft.dictations?.filter((d) => d.id !== id) };
}

// ponytail: a cópia local de uma fala da nova conversa tirada aqui fica órfã na pasta do app, porque o Desfazer ainda a usa.
export function removeDraftRecording(serverId: string, name: string, id: string, withText = false): ConversationDraft | null {
  const latest = readDraft(serverId, name);
  if (!latest) return null;
  const field = withoutDictation(latest, id, withText);
  const next: ConversationDraft = { ...field, revision: field.text !== latest.text ? latest.revision + 1 : latest.revision };
  // Vazio some, como no Composer: guardado, viraria rascunho a recuperar na sessão recriada.
  if (!next.text && !next.attachments.length && !next.recordings?.length && !next.submission) {
    clearDraft(serverId, name);
    return null;
  }
  writeDraft(serverId, name, next);
  return next;
}

/** Desfaz a retirada: texto, trechos e áudios voltam; anexo ou envio de depois dela fica como está. */
export function restoreDraftRecording(serverId: string, name: string, before: ConversationDraft): ConversationDraft {
  const latest = readDraft(serverId, name) ?? { ...before, attachments: [] };
  const next: ConversationDraft = { ...latest, text: before.text, spans: before.spans, dictations: before.dictations,
    revision: Math.max(latest.revision, before.revision) + 1, recordings: mergeRecordings(before.recordings, latest.recordings) };
  writeDraft(serverId, name, next);
  return next;
}
/** Os áudios que só existem no aparelho e saíram do campo com um envio que não acabou voltam a ele. */
export function withHeldAudios(draft: ConversationDraft): ConversationDraft {
  if (!draft.submission?.held) return draft;
  const { held, ...submission } = draft.submission;
  return { ...draft, submission, recordings: mergeRecordings(held.recordings, draft.recordings), dictations: mergeDictations(held, draft) };
}
/** Ao abrir a conversa sem envio em curso neste processo. */
export function recoverHeldAudios(serverId: string, name: string): void {
  const draft = readDraft(serverId, name);
  if (draft?.submission?.held) writeDraft(serverId, name, withHeldAudios(draft));
}

/** As falas que só existem no aparelho, como anexos: descartado o texto delas, é assim que o Desfazer as devolve. */
export const localVoices = ({ recordings = [], dictations }: Dictations): DraftAttachment[] => recordings.flatMap(({ id, uri }) => {
  if (!uri) return [];
  const extension = uri.split('.').pop();
  return [{ uri, name: `ditado.${extension}`, mime: `audio/${extension}`, kind: 'file', voiceId: id, durationMs: dictations?.find((d) => d.id === id)?.durationMs }];
});

// Envio incerto que chegou: o aviso sai junto com o que a falha devolveu ao campo e ninguém mexeu.
export function deliveredDraft(draft: ConversationDraft): ConversationDraft {
  const sent = draft.submission;
  if (!sent) return draft;
  const restored = draft.text.trim() === (sent.typed ?? sent.text).trim();
  const recordings = draft.recordings?.filter((r) => !sent.recordingIds?.includes(r.id));
  return { ...draft, submission: null,
    // O caminho do upload está no texto enviado; anexo colado depois não tem e fica.
    attachments: draft.attachments.filter((a) => !a.uploadedPath || !sent.text.includes(a.uploadedPath)),
    ...(recordings ? { recordings } : {}),
    ...(restored ? { text: '', revision: draft.revision + 1 } : {}) };
}

export const readRecoverableDraft = (serverId: string, name: string) => readAt(recoverableKeyOf(serverId, name));
export const writeRecoverableDraft = (serverId: string, name: string, value: ConversationDraft) =>
  writeAt(recoverableKeyOf(serverId, name), value);
export const clearRecoverableDraft = (serverId: string, name: string) => clearAt(recoverableKeyOf(serverId, name));

export const mergeAttachments = (a: readonly DraftAttachment[], b: readonly DraftAttachment[]) =>
  [...a, ...b.filter((x) => !a.some((y) => y.uri === x.uri))];
export const mergeRecordings = (a: ConversationDraft['recordings'] = [], b: ConversationDraft['recordings'] = []) =>
  [...a, ...b.filter((recording) => !a.some((existing) => existing.id === recording.id))];
export const joinDrafts = (before: string, after: string) => (before.trim() && after.trim() ? `${before}\n${after}` : before.trim() ? before : after);

// Guarda o antigo antes de a sessão recriada gravar; um pendente de outra recriação é somado, nunca trocado.
export function keepRecoverable(serverId: string, name: string, draft: ConversationDraft): ConversationDraft {
  const old = withHeldAudios(draft);
  const pending = readRecoverableDraft(serverId, name);
  // Sem transcript, duas sessões podem ter a mesma revisão: só a vida separa o pendente desta do da outra.
  const same = pending && pending.transcript === old.transcript && pending.revision === old.revision
    && (old.transcript !== null || sameLifeOwner(pending.life, old.life));
  if (same && old.attachments.every((a) => pending.attachments.some((x) => x.uri === a.uri))) return pending;
  const text = same ? pending.text : pending ? joinDrafts(pending.text, old.text) : old.text;
  const value = pending ? { ...old, text, ...spansFor(text, joinedSegments(pending, old, text)), dictations: mergeDictations(pending, old),
    attachments: mergeAttachments(pending.attachments, old.attachments), recordings: mergeRecordings(pending.recordings, old.recordings) } : old;
  writeRecoverableDraft(serverId, name, value);
  return value;
}

function readAt(key: string): ConversationDraft | null {
  let raw: string | undefined;
  try { raw = prefs.getString(key); } catch {
    throw new Error(m.draft_read_error());
  }
  if (raw === undefined) return null;

  let value: ConversationDraft;
  try { value = draftSchema.parse(JSON.parse(raw)); } catch {
    // O conteúdo continua guardado para recuperação; não expor JSON no erro.
    throw new Error(m.draft_invalid());
  }
  if (value.submission?.status === 'sending') value.submission.status = 'unknown';
  return value;
}

function writeAt(key: string, value: ConversationDraft): void {
  let validated: ConversationDraft;
  try { validated = draftSchema.parse(value); } catch {
    throw new Error(m.draft_write_error());
  }
  try { prefs.set(key, JSON.stringify(validated)); } catch {
    throw new Error(m.draft_write_error());
  }
}

function clearAt(key: string): void {
  try { prefs.remove(key); } catch {
    throw new Error(m.draft_clear_error());
  }
}

const dictationKeyOf = (serverId: string, name: string) => `draft.v1.dictation:${serverId}::${name}`;

// POST de ditado vivo neste processo: remontar o Composer não o dá por interrompido.
const inFlight = new Set<string>();
export function setDictationInFlight(serverId: string, name: string, id: string, on: boolean): void {
  const key = `${dictationKeyOf(serverId, name)}#${id}`;
  if (on) inFlight.add(key);
  else inFlight.delete(key);
}

// Áudio inteiro do ditado em pedaços ainda subindo, já com o texto pronto: até o fim, a cópia local é a única.
const audioSaving = new Set<string>();
export function setDictationAudioSaving(id: string, on: boolean): void {
  if (on) audioSaving.add(id);
  else audioSaving.delete(id);
}
export const dictationAudioSaving = (id: string): boolean => audioSaving.has(id);

// Cru já entregue, com a organização ainda no ar. Só em memória: app encerrado no meio fica com o cru.
const organizing = new Set<string>();
export function setDictationOrganizing(id: string, on: boolean): void {
  if (on) organizing.add(id);
  else organizing.delete(id);
}
export const dictationOrganizing = (id: string): boolean => organizing.has(id);
/** Ditados do campo cujo cru ainda vai ser trocado: trecho editado não troca, então não há o que esperar dele. */
export const organizingDictations = (draft: ConversationDraft | null): string[] =>
  (draft?.dictations ?? []).filter((d) => organizing.has(d.id) && intactDictation(draft, d.id)).map((d) => d.id);

// O rascunho só guarda o último ditado inserido: com outro por cima, o áudio do anterior ainda acha o caminho até ele.
const followedBy = new Map<string, string>();
function insertedIn(draft: ConversationDraft | null, id: string): boolean {
  for (let current: string | undefined = id; current; current = followedBy.get(current)) {
    if (draft?.dictationId === current) return true;
  }
  return false;
}

// Áudio que acabou de subir com a mensagem dele ainda saindo: só a falha do envio o devolve, junto com o texto.
const arrivedWhileSending = new Map<string, string>();
/** Tira da espera os áudios dos ditados deste envio, que acabou. */
export function takeArrivedAudio(dictations: ConversationDraft['dictations'] = []): NonNullable<ConversationDraft['recordings']> {
  return dictations.flatMap(({ id }) => {
    const serverPath = arrivedWhileSending.get(id);
    arrivedWhileSending.delete(id);
    return serverPath ? [{ id, serverPath }] : [];
  });
}

export function readDictation(serverId: string, name: string): DictationDraft | null {
  let raw: string | undefined;
  try { raw = prefs.getString(dictationKeyOf(serverId, name)); } catch { throw new Error(m.draft_read_error()); }
  if (raw === undefined) return null;
  let value: DictationDraft;
  try { value = dictationSchema.parse(JSON.parse(raw)); } catch { throw new Error(m.draft_invalid()); }
  if (readDraft(serverId, name)?.dictationId === value.id
    || readRecoverableDraft(serverId, name)?.dictationId === value.id) {
    return { ...value, status: 'applied', issue: m.draft_clear_error() };
  }
  // Sem POST vivo neste processo, reabrir só oferece repetição explícita.
  return value.status === 'pending' && !inFlight.has(`${dictationKeyOf(serverId, name)}#${value.id}`)
    ? { ...value, status: 'failed', issue: m.composer_ditado_interrompido() } : value;
}

export function writeDictation(serverId: string, name: string, value: DictationDraft): void {
  let validated: DictationDraft;
  try { validated = dictationSchema.parse(value); } catch { throw new Error(m.draft_write_error()); }
  // Outro POST desta conversa ainda no ar: gravar por cima perderia o áudio e o resultado dele.
  if (validated.status === 'pending') {
    let current: DictationDraft | null = null;
    // Guardado ilegível: o novo grava por cima, como no rascunho, mas deixa rastro.
    try { current = readDictation(serverId, name); } catch (e) { console.warn('dictation: unreadable stored dictation overwritten', e); }
    if (current?.status === 'pending' && current.id !== validated.id) throw new Error(m.composer_aguarde_transcricao());
  }
  try { prefs.set(dictationKeyOf(serverId, name), JSON.stringify(validated)); } catch { throw new Error(m.draft_write_error()); }
}

export const clearDictation = (serverId: string, name: string) => clearAt(dictationKeyOf(serverId, name));

export function associateDictationTranscript(serverId: string, name: string, transcript: string): DictationDraft | null {
  const voice = readDictation(serverId, name);
  if (!voice || voice.transcript !== null) return voice;
  const associated = { ...voice, transcript };
  writeDictation(serverId, name, associated);
  return associated;
}

/** Áudio do ditado em pedaços que terminou de subir depois do texto: o caminho vai ao ditado ainda
 *  guardado ou, já inserido, às gravações do rascunho, sem mudar a revisão. Falso = o ditado já saiu
 *  (enviado, descartado ou em envio): a gravação não pega carona na próxima mensagem. */
export function attachDictationPath(serverId: string, name: string, id: string, serverPath: string): boolean {
  const voice = readDictation(serverId, name);
  if (voice?.id === id && voice.status === 'ready') {
    if (!voice.serverPath) writeDictation(serverId, name, { ...voice, serverPath });
    return true;
  }
  const latest = readDraft(serverId, name);
  if (!latest) return false;
  // Na lista do rascunho, o ditado está no campo, mesmo com um envio anterior que falhou ainda à vista.
  if (!latest.dictations?.some((d) => d.id === id)) {
    if (latest.submission?.recordingIds?.includes(id)) arrivedWhileSending.set(id, serverPath);
    if (latest.submission || !insertedIn(latest, id)) return false;
  }
  if (!latest.recordings?.some((r) => r.id === id)) {
    writeDraft(serverId, name, { ...latest, recordings: [...(latest.recordings ?? []), { id, serverPath }] });
  }
  return true;
}

/** A subida do ditado em pedaços falhou depois do texto: o áudio só existe no aparelho. Fica com o ditado
 *  guardado ou, já inserido, num ditado aplicado (o do "Ditado já aplicado", com player e X), com a falha.
 *  Falso = o ditado já saiu ou outro ocupa o lugar: o áudio não é de mais ninguém. */
export function keepDictationAudio(serverId: string, name: string, voice: DictationDraft, issue: string): boolean {
  const stored = readDictation(serverId, name);
  if (stored) {
    if (stored.id !== voice.id) return false;
    if (stored.status === 'ready') writeDictation(serverId, name, { ...stored, issue });
    return true;
  }
  if (!insertedIn(readDraft(serverId, name), voice.id)) return false;
  writeDictation(serverId, name, { ...voice, status: 'applied', issue });
  return true;
}

/** O áudio do ditado como anexo de uma mensagem. */
export const dictationVoice = ({ id, audio, durationMs }: DictationDraft): DraftAttachment | null =>
  audio && { ...withoutUpload(audio), voiceId: id, durationMs };

const emptyDraft = (transcript: string | null): ConversationDraft =>
  ({ version: 1, text: '', revision: 0, transcript, attachments: [], submission: null });

/** Áudio de outra sessão que teve este nome: soma ao "rascunho anterior", sem mexer no que já estava nele. */
export function setVoiceAside(serverId: string, name: string, voice: DraftAttachment, owner: { transcript: string | null; life?: string }): ConversationDraft {
  const previous = readRecoverableDraft(serverId, name) ?? { ...emptyDraft(owner.transcript), revision: Date.now(), ...(owner.life ? { life: owner.life } : {}) };
  const value = { ...previous, attachments: mergeAttachments(previous.attachments, [voice]) };
  writeRecoverableDraft(serverId, name, value);
  return value;
}

/** O que outra sessão deixou neste nome, com o ditado que não virou texto, passa ao "rascunho anterior", e o nome fica livre. */
export function retireDraft(serverId: string, name: string, { waitingToo = true } = {}): void {
  const current = readDraft(serverId, name);
  const stale = current && withHeldAudios(current);
  let voice: DictationDraft | null = null;
  // Ilegível, fica na chave dele: não pode travar quem precisa do nome.
  try { voice = readDictation(serverId, name); } catch (e) { console.warn('dictation: unreadable stored dictation kept', e); }
  // O áudio que esperava no nome não pode ir na mensagem de quem vem depois. O sem fala nunca vai sozinho: fica na linha.
  const waiting = waitingToo ? waitingDictations(usePendingDictations.getState(), chatScreen(serverId, name)).filter((x) => !x.silent) : [];
  if (!stale && !voice && !waiting.length) return;
  // Revisão que nenhum outro rascunho tem: a mesma o faria passar por um já guardado.
  const base = stale ?? { ...emptyDraft(voice?.transcript ?? waiting[0]?.transcript ?? null), revision: Date.now() };
  // O envio incerto já tirou o texto do campo: ele volta como texto do rascunho anterior.
  const typed = base.submission && !base.text.trim() ? { ...base, text: base.submission.text, submission: null } : base;
  const audio = voice && voice.status !== 'applied' && !voice.text ? dictationVoice(voice) : null;
  const voices = [...(audio ? [audio] : []), ...waiting.map(dictationAttachment)];
  const kept: ConversationDraft = { ...typed, attachments: voices.length ? mergeAttachments(typed.attachments, voices) : typed.attachments,
    ...(voice?.status === 'ready' ? { text: joinDrafts(typed.text, voice.text) } : {}) };
  if (kept.text.trim() || kept.attachments.length || kept.recordings?.length) keepRecoverable(serverId, name, kept);
  clearDraft(serverId, name);
  if (voice) clearDictation(serverId, name);
  forgetDictations(waiting.map((x) => x.id));
}

function movePending(serverId: string, from: string, to: string): void {
  const { items } = usePendingDictations.getState();
  const [old, screen] = [chatScreen(serverId, from), chatScreen(serverId, to)];
  if (!items.some((x) => x.screen === old) || savePending(items.map((x) => (x.screen === old ? { ...x, screen } : x)))) return;
  savePending(items);
  throw new Error(m.draft_write_error());
}

/** A sessão mudou de nome: rascunho, ditado e áudio dela vão junto. O texto cru passa sem leitura: ilegível, também não se perde. */
export function moveDrafts(serverId: string, from: string, to: string): void {
  if (from === to) return;
  // O áudio à espera no nome novo pode já ser desta sessão: quem separa pelo dono é a conversa aberta.
  retireDraft(serverId, to, { waitingToo: false });
  // Antes de as chaves antigas saírem: falhando, a próxima abertura ainda acha o nome antigo.
  movePending(serverId, from, to);
  const previous = readRecoverableDraft(serverId, from);
  if (previous) keepRecoverable(serverId, to, previous);
  for (const keyFor of [keyOf, dictationKeyOf]) {
    const raw = prefs.getString(keyFor(serverId, from));
    if (raw !== undefined) prefs.set(keyFor(serverId, to), raw);
  }
  for (const keyFor of [keyOf, recoverableKeyOf, dictationKeyOf]) prefs.remove(keyFor(serverId, from));
}

/** Nome trocado noutro aparelho, ou no meio de um ditado: o que ficou num nome sem sessão é desta conversa quando o transcript ou a
 *  vida são os dela. Verdadeiro = achou algo. */
export function adoptRenamedDrafts(serverId: string, name: string, transcript: string | null, life: string | null, live: readonly string[]): boolean {
  if (transcript === null && life === null) return false;
  const names = new Set<string>();
  const adopt = (other: string, owner: { transcript?: unknown; life?: unknown } | null) => {
    if (transcript !== null && owner?.transcript ? owner.transcript === transcript
      : life !== null && typeof owner?.life === 'string' && sameLifeOwner(owner.life, life)) names.add(other);
  };
  for (const key of prefs.getAllKeys()) {
    const prefix = [keyOf(serverId, ''), dictationKeyOf(serverId, '')].find((p) => key.startsWith(p));
    const other = prefix && key.slice(prefix.length);
    if (!other || other === name || live.includes(other)) continue;
    try { adopt(other, JSON.parse(prefs.getString(key) ?? 'null')); } catch { continue; }
  }
  const screens = chatScreen(serverId, '');
  for (const item of usePendingDictations.getState().items) {
    const other = item.screen.startsWith(screens) ? item.screen.slice(screens.length) : '';
    if (other && other !== name && !live.includes(other)) adopt(other, item);
  }
  for (const other of names) {
    // O campo já tem texto desta sessão: o que chega fica à parte, em "rascunho anterior".
    const current = readDraft(serverId, name);
    if (current && !draftOfAnotherSession(current, transcript, life)) {
      movePending(serverId, other, name);
      retireDraft(serverId, other);
      const previous = readRecoverableDraft(serverId, other);
      if (previous) keepRecoverable(serverId, name, previous);
      clearRecoverableDraft(serverId, other);
    } else moveDrafts(serverId, other, name);
  }
  return names.size > 0;
}

export function finishDictation(serverId: string, name: string, id: string,
  result: Pick<DictationDraft, 'text' | 'raw' | 'issue'> & Partial<Pick<DictationDraft, 'serverPath' | 'applied'>>, active: boolean,
): { draft: ConversationDraft | null; dictation: DictationDraft | null } {
  const voice = readDictation(serverId, name);
  if (!voice || voice.id !== id) return { draft: null, dictation: voice };
  if (voice.status === 'applied') return { draft: null, dictation: voice };
  const completed: DictationDraft = { ...voice, ...result, status: 'ready', silent: undefined };
  writeDictation(serverId, name, completed);
  const latest = readDraft(serverId, name);
  if (!active || !latest || latest.revision !== voice.draftRevision
    || (voice.transcript !== null && latest.transcript !== voice.transcript)) {
    return { draft: null, dictation: completed };
  }
  return insertDictation(serverId, name, latest, completed);
}

/** O organizado (ou a falha dele) chegou depois do cru: vai ao ditado ainda guardado ou ao trecho dele no rascunho. Devolve o
 *  rascunho que o recebeu; nulo quando o ditado ainda espera ser inserido ou já saiu. */
export function applyOrganizedDictation(serverId: string, name: string, id: string,
  result: { text: string; applied: string; issue: string }): ConversationDraft | null {
  const voice = readDictation(serverId, name);
  if (voice?.id === id && voice.status === 'ready') {
    writeDictation(serverId, name, { ...voice, text: result.text, applied: result.applied,
      issue: [voice.issue, result.issue].filter(Boolean).join(' · ') });
    return null;
  }
  const latest = readDraft(serverId, name);
  if (!latest?.dictations?.some((d) => d.id === id)) return null;
  // A revisão não avança: o ditado seguinte e o Enviar pendente esperam por ela, e ninguém mexeu no rascunho.
  const next = withDictationVersion(latest, id, result.applied, result.text, result.issue);
  writeDraft(serverId, name, next);
  return next;
}

export function recoverDictation(serverId: string, name: string, id: string): ReturnType<typeof finishDictation> {
  const voice = readDictation(serverId, name);
  if (!voice || voice.id !== id || voice.status !== 'ready' || !voice.text) return { draft: null, dictation: voice };
  const latest = readDraft(serverId, name)
    ?? { version: 1 as const, text: '', revision: 0, transcript: null, attachments: [], submission: null };
  return insertDictation(serverId, name, latest, voice);
}

// Entra sozinho só com o rascunho como estava ao gravar e na mesma conversa (jsonl).
export function applyReadyDictation(serverId: string, name: string, transcript: string | null, life: string | null = null):
  (ReturnType<typeof finishDictation> & { voice: DictationDraft }) | null {
  const voice = readDictation(serverId, name);
  if (!voice || voice.status !== 'ready' || !voice.text) return null;
  if (voice.transcript !== null && voice.transcript !== transcript) return null;
  const latest = readDraft(serverId, name)
    ?? { version: 1 as const, text: '', revision: 0, transcript, attachments: [], submission: null };
  if (latest.revision !== voice.draftRevision) return null;
  if (voice.transcript !== null && latest.transcript !== null && latest.transcript !== voice.transcript) return null;
  // Nome reaproveitado: o ditado pronto e o rascunho são da sessão anterior, que o campo novo não recebe.
  if (draftOfAnotherSession(latest, transcript, life)) return null;
  return { ...insertDictation(serverId, name, latest, voice), voice };
}

function insertDictation(serverId: string, name: string, latest: ConversationDraft, voice: DictationDraft): ReturnType<typeof finishDictation> {
  // Texto e identidade entram juntos; falhar a limpeza depois não reoferece a mesma inserção.
  const next: ConversationDraft = { ...withDictation(latest, { ...voice, applied: voice.applied ?? voice.estilo ?? 'cru' }),
    revision: latest.revision + 1, dictationId: voice.id,
    ...(voice.serverPath ? { recordings: [...(latest.recordings ?? []).filter((recording) => recording.id !== voice.id),
      { id: voice.id, serverPath: voice.serverPath }] } : {}),
  };
  writeDraft(serverId, name, next);
  if (latest.dictationId && latest.dictationId !== voice.id && latest.text.trim()) followedBy.set(latest.dictationId, voice.id);
  try { clearDictation(serverId, name); } catch {
    return { draft: next, dictation: { ...voice, status: 'applied', issue: m.draft_clear_error() } };
  }
  return { draft: next, dictation: null };
}

// A geração (`:g:N`) sobe quando o agente religa na mesma sessão; o rascunho é da chave, como os arquivos dela.
const lifeOwner = (life: string) => /^(k:[0-9a-f]{32}):g:[1-9]\d*$/i.exec(life)?.[1] ?? life;

/** A mesma vida, contando outra geração da mesma chave como ela; sem vida dos dois lados também é igual. */
export const sameLifeOwner = (a: string | undefined, b: string | undefined) => (a ? lifeOwner(a) : null) === (b ? lifeOwner(b) : null);

/** O rascunho é de outra sessão que teve este nome: o transcript decide; sem ele, a vida. */
export function draftOfAnotherSession(draft: Pick<ConversationDraft, 'transcript' | 'life'>, transcript: string | null, life: string | null): boolean {
  // Reabrir a mesma conversa troca a vida (`t:` do nascimento, `k:` da chave) e mantém o transcript.
  if (transcript !== null && draft.transcript !== null) return draft.transcript !== transcript;
  return life !== null && !!draft.life && lifeOwner(draft.life) !== lifeOwner(life);
}

export function resolveDraftTranscript(serverId: string, name: string, transcript: string | null, life: string | null = null): {
  draft: ConversationDraft | null;
  recoverable: ConversationDraft | null;
} {
  const draft = readDraft(serverId, name);
  if (!draft) return { draft: null, recoverable: null };
  // O consumidor conserva recoverable antes de gravar texto da sessão recriada.
  if (draftOfAnotherSession(draft, transcript, life)) return { draft: null, recoverable: draft };
  const addTranscript = draft.transcript === null && transcript !== null;
  const addLife = life !== null && (!draft.life || lifeOwner(draft.life) !== lifeOwner(life));
  if (!addTranscript && !addLife) return { draft, recoverable: null };
  const associated = { ...draft, ...(addTranscript ? { transcript } : {}), ...(addLife ? { life } : {}) };
  writeDraft(serverId, name, associated);
  return { draft: associated, recoverable: null };
}
