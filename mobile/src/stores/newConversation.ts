import { create } from 'zustand';
import {
  basename, createSessionForServer, fetchSessionsForServer, getCreationProgress, getHistory, isInputRefusal, placementElsewhereBody,
  composeWithContextRefs, sanitizeSessionName, sendInputForServer, transitionFirstConversation, uniqueSessionName,
} from '@hangar/core';
import type {
  ChatEvent, CreateSessionBody, FirstConversationAttempt, FirstConversationEvent, Server, SessionInfo,
} from '@hangar/core';
import { contextRefsKey, contextRefsSnapshot, holdMentionRefs, reconcileSessionContextRefs, refsSeenFrom, type DraftContextRef } from './contextRefs';
import { prefs } from './prefs';
import { useServers } from './servers';
import {
  clearDraft, dictatedSchema, pendingMediaUpload, readDraft, retireDraft, withoutUpload, writeDraft, type Dictations, type DraftAttachment,
} from './drafts';
import { resetCreatedChat, submitConversationDraft } from './chat';
import { recordOpenCodeModel } from './openCodePicker';
import * as m from '@hangar/core/src/paraglide/messages';
import { uploadAttachment, uploadGone } from './attachmentUpload';
import { ensureAiConsent, hasAiConsent } from '../features/aiConsent/aiConsent';
import { forgetDictations, setDictationBusy, usePendingDictations } from './pendingDictations';
import { voiceRequest } from './voiceRequest';

// O servidor expande na abertura: o app não sabe a pasta do usuário e ela costuma estar fora das raízes.
export const NO_PROJECT_CWD = '~';

export type NewConversationIssue =
  | { kind: 'rejected'; message: string }
  | { kind: 'unknown'; message: string; events?: ChatEvent[] }
  | { kind: 'in_progress'; message: string }
  | { kind: 'not_found'; message: string }
  | { kind: 'conflict'; message: string }
  | { kind: 'candidate'; message: string; session: SessionInfo }
  | { kind: 'recover_failed'; message: string }
  | { kind: 'local'; message: string };

export type NewConversationInput = {
  // Sem `name`, o store gera o nome estável; com ele, o nome escolhido fica congelado na tentativa.
  body: Omit<CreateSessionBody, 'name' | 'cwd'> & { cwd: string; name?: string };
  // Nome da reserva pré-aquecida (`body.prewarm`): sem nome digitado, é o que a adoção espera.
  reserveName?: string;
  text: string;
  // Escolhidos antes de a sessão existir: o upload é por sessão, então eles sobem depois que ela nasce.
  attachments?: DraftAttachment[];
  // Os ditados que estão no texto, com o áudio ainda no aparelho.
  dictated?: Dictations;
  // As menções (`@`) que estão no texto.
  refs?: DraftContextRef[];
  // "Abrir na <máquina>" da regra de projeto: o pedido vai a `via` (id do app), que o encaminha à máquina `machine`
  // (o identificador que ela informa). A tentativa, a primeira mensagem e a conversa são da máquina da regra.
  forward?: { via: string; machine: string } | null;
};

// Vídeo leva os quadros e a fala, como no desktop; o envio por terminal recusa quebra de linha.
export const attachInsert = (attach: DraftAttachment, path: string) => [
  `📎 ${attach.kind === 'image' ? m.board_imagem() : m.board_arquivo()}: ${path}`,
  ...(attach.uploadedFrames ?? []).map((frame) => `📎 ${m.board_imagem()}: ${frame}`),
  ...(attach.uploadedSpeech?.trim() ? [m.composer_fala_video({ texto: attach.uploadedSpeech.replace(/\s+/g, ' ').trim() })] : []),
  // Depois do caminho, que a bolha lê até o primeiro espaço: a frase vai ao agente e a conversa mostra só o áudio.
  ...(attach.voiceId ? [voiceRequest(attach.durationMs)] : []),
].join(' ');
export const withAttach = (text: string, insert: string) => (text ? `${text} — ${insert}` : insert);

function isDraftAttachment(value: unknown): value is DraftAttachment {
  const a = value as Partial<DraftAttachment> | null;
  return !!a && typeof a.uri === 'string' && typeof a.name === 'string' && typeof a.mime === 'string'
    && (a.kind === 'image' || a.kind === 'file');
}

// Campo extra da tentativa: as transições do core espalham o objeto e o preservam. A versão anterior
// gravava um anexo só, em `attachment`: a tentativa dela ainda guardada no aparelho não perde o anexo.
export function attemptAttachments(attempt: FirstConversationAttempt): DraftAttachment[] {
  const { attachments, attachment } = attempt as { attachments?: unknown; attachment?: unknown };
  const list: unknown[] = Array.isArray(attachments) ? attachments : attachment ? [attachment] : [];
  return list.filter(isDraftAttachment);
}

/** Os ditados do texto desta tentativa. */
export const attemptDictated = (attempt: FirstConversationAttempt): Dictations =>
  dictatedSchema.safeParse((attempt as { dictated?: unknown }).dictated).data ?? {};

/** As menções do texto desta tentativa, como a bandeja da conversa nova as guarda. */
export function attemptMentions(attempt: FirstConversationAttempt): DraftContextRef[] {
  const { refs } = attempt as { refs?: unknown };
  return Array.isArray(refs) ? refs as DraftContextRef[] : [];
}
const attemptRefs = (attempt: FirstConversationAttempt): DraftContextRef[] => refsSeenFrom(attemptMentions(attempt), attempt.serverId,
  !!useServers.getState().servers.find((s) => s.id === attempt.serverId)?.invite);

/** As menções, o texto digitado e a citação dos anexos (`inserts`). */
function messageWith(attempt: FirstConversationAttempt, inserts: readonly string[] = []): string {
  const refs = attemptRefs(attempt);
  const typed = refs.length ? composeWithContextRefs(refs, attempt.text) : attempt.text;
  return inserts.length ? withAttach(typed.trim(), inserts.join(' ')) : typed;
}

/** Áudios presos a uma criação em curso ou incerta: o texto deles está nela, e não no campo. */
export const recordingsInCreation = (attempts: Record<string, FirstConversationAttempt>): Set<string> =>
  new Set(Object.values(attempts).flatMap((a) => (a.phase === 'draft' ? [] : (attemptDictated(a).recordings ?? []).map((r) => r.id))));

// O upload mora no rascunho da sessão, onde o composer da conversa também o grava: caminho e, no
// vídeo, quadros e fala ou o id da mídia ainda pendente.
function uploadedCopy(attempt: FirstConversationAttempt, attach: DraftAttachment): DraftAttachment | null {
  if (!attempt.sessionName) return null;
  let kept: DraftAttachment | null | undefined;
  try { kept = readDraft(attempt.serverId, attempt.sessionName)?.attachments.find((a) => a.uri === attach.uri); } catch { return null; }
  const done = kept?.uploadedFor;
  return kept?.uri === attach.uri && kept.uploadedPath && done?.serverId === attempt.serverId
    && done.name === attempt.sessionName ? kept : null;
}

// Anexo que a pessoa tirou do rascunho da conversa saiu da primeira mensagem; sem rascunho, valem todos.
function remainingAttachments(attempt: FirstConversationAttempt): DraftAttachment[] {
  const all = attemptAttachments(attempt);
  if (!attempt.sessionName) return all;
  let draft: ReturnType<typeof readDraft>;
  try { draft = readDraft(attempt.serverId, attempt.sessionName); } catch { return all; }
  return draft ? all.filter((a) => draft.attachments.some((d) => d.uri === a.uri)) : all;
}

// A primeira mensagem como ela sai: as menções, o texto digitado e, com os anexos já enviados, a citação de todos,
// na ordem da escolha e numa linha só, como o composer da conversa.
export function firstInputMessage(attempt: FirstConversationAttempt): string {
  const inserts: string[] = [];
  for (const attach of remainingAttachments(attempt)) {
    const kept = uploadedCopy(attempt, attach);
    if (!kept?.uploadedPath) return messageWith(attempt);
    inserts.push(attachInsert(kept, kept.uploadedPath));
  }
  return messageWith(attempt, inserts);
}

type State = {
  attempts: Record<string, FirstConversationAttempt>;
  issues: Record<string, NewConversationIssue | null>;
  busy: Record<string, boolean>;
};

const KEY = (serverId: string) => `create.attempt.v1:${serverId}`;
const PHASES = new Set(['draft', 'creating', 'create_unknown', 'created', 'sending', 'send_unknown', 'sent']);
// Promessas em voo por servidor: dois toques (ou remontagem) no meio do GET/POST recebem a mesma.
const inFlight = new Map<string, Promise<void>>();
const refusedNames = new Map<string, Set<string>>();

export const useNewConversation = create<State>(() => ({ attempts: {}, issues: {}, busy: {} }));

function setIssue(serverId: string, issue: NewConversationIssue | null) {
  useNewConversation.setState((s) => ({ issues: { ...s.issues, [serverId]: issue } }));
}

function isAttempt(value: unknown, serverId: string): value is FirstConversationAttempt {
  if (value === null || typeof value !== 'object') return false;
  const a = value as Record<string, unknown>;
  const body = a.body as Record<string, unknown> | null;
  return typeof a.id === 'string' && a.serverId === serverId && typeof a.text === 'string'
    && typeof a.phase === 'string' && PHASES.has(a.phase)
    && (a.sessionName === null || typeof a.sessionName === 'string')
    && body !== null && typeof body === 'object'
    && typeof body.name === 'string' && typeof body.cwd === 'string';
}

const voiceIds = (list: readonly DraftAttachment[] = []) => list.flatMap((a) => a.voiceId ?? []);

// Outra máquina pode estar criando com o mesmo áudio: a reserva dela fica.
function releaseVoice(serverId: string, list: readonly DraftAttachment[] | undefined): void {
  const held = Object.values(useNewConversation.getState().attempts)
    .flatMap((a) => (a.serverId !== serverId && a.phase !== 'draft' && !a.sessionName ? voiceIds(attemptAttachments(a)) : []));
  setDictationBusy(voiceIds(list).filter((id) => !held.includes(id)), false);
}

// A fala que vai como anexo fica presa enquanto a criação corre ou está incerta. Nada nasceu: volta a esperar na tela. A
// sessão nasceu: o arquivo passa a ser anexo do rascunho dela, que só o solta com o envio confirmado.
function settleVoice(attempt: FirstConversationAttempt): void {
  const list = attemptAttachments(attempt);
  const ids = voiceIds(list);
  if (attempt.sessionName) {
    const moved = [...ids, ...(attemptDictated(attempt).recordings ?? []).map((r) => r.id)];
    if (moved.length) forgetDictations(moved);
    return;
  }
  if (!ids.length) return;
  if (attempt.phase === 'draft') releaseVoice(attempt.serverId, list);
  else setDictationBusy(ids, true);
}

// Com a sessão criada, as menções esperam na bandeja dela, junto do rascunho, até a entrega. Só na mudança de fase: gravar
// de novo a mesma não devolve a que a pessoa tirou.
function settleMentions(attempt: FirstConversationAttempt, before: FirstConversationAttempt | undefined): void {
  if (!attempt.sessionName || (before?.id === attempt.id && before.phase === attempt.phase)) return;
  const key = contextRefsKey(attempt.serverId, attempt.sessionName);
  if (attempt.phase === 'sent') {
    // O que a pessoa já escreveu depois desta mensagem continua citando.
    let text = '';
    try { text = readDraft(attempt.serverId, attempt.sessionName)?.text ?? ''; } catch { /* sem rascunho legível, nada a citar */ }
    reconcileSessionContextRefs(key, text);
  } else if (attempt.phase !== 'sending') {
    // Numa recusa depois da primeira, a conta que a pessoa trocou na bandeja vale mais que a da tentativa.
    const kept = before?.id === attempt.id && before.sessionName ? contextRefsSnapshot(key) : [];
    holdMentionRefs(key, attemptRefs(attempt).filter((ref) => ref.kind !== 'model' || !kept.some((r) => r.kind === 'model' && r.token === ref.token)));
  }
}

// Grava antes de publicar na memória: o que a tela mostra sempre existe no disco.
function persist(attempt: FirstConversationAttempt): void {
  prefs.set(KEY(attempt.serverId), JSON.stringify(attempt));
  // O ACK da criação fica guardado mesmo se a transferência ao rascunho falhar.
  if (attempt.sessionName && !readDraft(attempt.serverId, attempt.sessionName)) {
    const { recordings, ...dictated } = attemptDictated(attempt);
    // Tirado do campo depois do envio, ou já entregue a outra conversa, o áudio não vem.
    const kept = usePendingDictations.getState().items.filter((x) => recordings?.some((r) => r.id === x.id)).map(({ id, uri }) => ({ id, uri }));
    const sent = attempt.phase === 'sent';
    writeDraft(attempt.serverId, attempt.sessionName, {
      version: 1, text: sent ? '' : attempt.text, revision: 1,
      transcript: null, attachments: sent ? [] : attemptAttachments(attempt), submission: null,
      ...(sent ? {} : { ...dictated, ...(kept.length ? { recordings: kept } : {}) }),
    });
  }
  const before = useNewConversation.getState().attempts[attempt.serverId];
  useNewConversation.setState((s) => ({ attempts: { ...s.attempts, [attempt.serverId]: attempt } }));
  settleVoice(attempt);
  settleMentions(attempt, before);
}

// Só aplica o evento se a tentativa gravada ainda é a mesma: resultado antigo nunca pisa na nova.
function apply(attempt: FirstConversationAttempt, event: FirstConversationEvent): FirstConversationAttempt | null {
  const current = useNewConversation.getState().attempts[attempt.serverId];
  if (!current || current.id !== attempt.id) return null;
  const next = transitionFirstConversation(current, event);
  if (next !== current) persist(next);
  return next;
}

function serverById(serverId: string): Server | null {
  return useServers.getState().servers.find((s) => s.id === serverId) ?? null;
}

function statusOf(cause: unknown): number | null {
  const status = (cause as { status?: unknown } | null)?.status;
  return typeof status === 'number' ? status : null;
}

function messageOf(cause: unknown): string {
  return cause instanceof Error && cause.message ? cause.message : m.criar_sessao_erro();
}

// O porteiro da subida responde só o código: a pessoa lê a frase, não o "503: server_starting".
function refusalOf(cause: unknown): string {
  return (cause as { code?: unknown } | null)?.code === 'server_starting'
    ? m.nova_conversa_envio_servidor_subindo()
    : m.nova_conversa_envio_recusado({ erro: messageOf(cause) });
}

function newId(): string {
  return `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`;
}

// Nome de quem deixou o campo em branco, pela regra das outras telas e do servidor (pasta, depois pasta-2). A lista
// só evita um nome já visível: o backend arbitra. `known` diz se ela respondeu.
export async function autoSessionName(server: Server, cwd: string, refused: Iterable<string> = []): Promise<{ name: string; known: boolean }> {
  let taken = new Set<string>();
  let known = true;
  try { taken = new Set((await fetchSessionsForServer(server)).map((s) => s.name)); } catch { known = false; }
  for (const name of refused) taken.add(name);
  return { name: uniqueSessionName(basename(cwd), taken), known };
}

// Processo reaberto: creating/sending não voltam a disparar POST, viram incertos.
export function restoreAttempt(serverId: string): FirstConversationAttempt | null {
  const raw = prefs.getString(KEY(serverId));
  if (raw === undefined) return null;
  let parsed: unknown;
  try { parsed = JSON.parse(raw); } catch { parsed = null; }
  if (!isAttempt(parsed, serverId)) {
    prefs.remove(KEY(serverId));
    setIssue(serverId, { kind: 'local', message: m.nova_conversa_tentativa_invalida() });
    return null;
  }
  const memory = useNewConversation.getState().attempts[serverId];
  if (memory?.id === parsed.id && inFlight.has(serverId)) return memory;
  let attempt = parsed;
  if (attempt.phase === 'creating') attempt = transitionFirstConversation(attempt, { type: 'create_unknown' });
  if (attempt.phase === 'sending') attempt = transitionFirstConversation(attempt, { type: 'send_unknown' });
  try { persist(attempt); } catch {
    setIssue(serverId, { kind: 'local', message: m.nova_conversa_salvar_erro() });
    return null;
  }
  if (attempt.phase === 'create_unknown' && !useNewConversation.getState().issues[serverId]) {
    setIssue(serverId, { kind: 'unknown', message: m.nova_conversa_criacao_incerta() });
  }
  if (attempt.phase === 'send_unknown' && !useNewConversation.getState().issues[serverId]) {
    setIssue(serverId, { kind: 'unknown', message: m.nova_conversa_envio_incerto() });
  }
  return attempt;
}

/** As tentativas de todas as máquinas: a que ficou noutra também segura o áudio que leva, e sem lê-la ele teria dois donos. */
export function restoreAttempts(): void {
  for (const { id } of useServers.getState().servers) restoreAttempt(id);
}

async function runCreate(serverId: string, input: NewConversationInput, retried = false): Promise<void> {
  const current = useNewConversation.getState().attempts[serverId] ?? restoreAttempt(serverId);
  if (!current && prefs.getString(KEY(serverId)) !== undefined) return;
  if (current && current.phase !== 'draft') return;

  const server = serverById(serverId);
  const creator = input.forward ? serverById(input.forward.via) : server;
  if (!server || !creator) { setIssue(serverId, { kind: 'local', message: m.nova_conversa_servidor_ausente() }); return; }

  // Antes da lista de nomes: um "transcrever de novo" nessa espera tiraria do disco o áudio que esta mensagem leva.
  setDictationBusy(voiceIds(input.attachments), true);
  // Nome escolhido pela pessoa não ganha sufixo: conflito volta como 409 e ela decide.
  const explicit = input.body.name?.trim();
  const id = newId();
  // Nome automático já recusado não volta: sem a lista, o mesmo nome seria recusado a cada envio.
  // A reserva guarda o nome dela no servidor; a repetição por nome em uso volta ao automático.
  // Encaminhada, a reserva (e o nome dela) é da máquina daqui, não da que cria.
  const finalName = explicit || (!retried && !input.forward && input.reserveName)
    || (await autoSessionName(server, input.body.cwd, refusedNames.get(serverId) ?? [])).name;
  // A reserva só vai com o nome dela: outro nome (digitado ou da repetição) a deixaria adotada sob nome errado.
  const { prewarm, ...base } = input.body;
  // Branch nova sem nome digitado segue o nome final da sessão, só conhecido aqui, com a limpeza que o
  // backend faz no nome: o digitado pode ter espaço e acento.
  const body = { ...base, name: finalName, ...(prewarm && finalName === input.reserveName ? { prewarm } : {}),
    ...(input.body.new_branch && !input.body.branch?.trim() ? { branch: sanitizeSessionName(finalName) } : {}) };
  const draft: FirstConversationAttempt = Object.assign({
    id, serverId, text: input.text, phase: 'draft' as const, sessionName: null,
    body: input.forward ? placementElsewhereBody(body, input.forward.machine) : body,
  }, input.attachments?.length ? { attachments: input.attachments } : {}, input.dictated ? { dictated: input.dictated } : {},
  input.refs?.length ? { refs: input.refs } : {});
  const creating = transitionFirstConversation(draft, { type: 'begin' });
  try { persist(creating); } catch {
    releaseVoice(serverId, input.attachments);
    setIssue(serverId, { kind: 'local', message: m.nova_conversa_salvar_erro() });
    return;
  }
  setIssue(serverId, null);

  let session: SessionInfo;
  try {
    session = await createSessionForServer(creator, creating.body);
    resetCreatedChat(serverId, session.name);
    recordOpenCodeModel(creating.body.provider, creating.body.model);
  } catch (cause) {
    const status = statusOf(cause);
    // 4xx definitivo não criou nada; 409, 408, 5xx e rede podem ter criado. Nome em uso é recusa:
    // a sessão com esse nome é outra, e recuperá-la pelo nome mandaria a mensagem para a conversa errada.
    const nameInUse = (cause as { code?: unknown } | null)?.code === 'erro_nome_em_uso';
    if (nameInUse && !explicit) refusedNames.set(serverId, new Set([...(refusedNames.get(serverId) ?? []), finalName]));
    const rejected = nameInUse
      || (status !== null && status >= 400 && status < 500 && status !== 408 && status !== 409);
    if (!apply(creating, { type: rejected ? 'create_rejected' : 'create_unknown' })) return;
    // Nome automático em uso (lista fora do ar, ou outra tela criou no meio): uma tentativa com o próximo.
    if (nameInUse && !explicit && !retried) return runCreate(serverId, input, true);
    setIssue(serverId, rejected
      ? { kind: 'rejected', message: messageOf(cause) }
      : status === 409
        ? { kind: 'conflict', message: messageOf(cause) }
        : { kind: 'unknown', message: m.nova_conversa_criacao_incerta() });
    return;
  }
  try {
    // Nome reaproveitado: o rascunho de outra sessão que teve o nome esconderia os anexos desta primeira mensagem.
    retireDraft(serverId, session.name);
    apply(creating, { type: 'create_ok', sessionName: session.name });
  } catch {
    // Mantém uma recuperação por leitura disponível, sem publicar destino sem rascunho durável.
    useNewConversation.setState((s) => ({ attempts: { ...s.attempts, [serverId]: {
      ...creating, phase: 'create_unknown',
    } } }));
    setIssue(serverId, { kind: 'local', message: m.nova_conversa_salvar_erro() });
  }
}

function exclusive(serverId: string, work: () => Promise<void>): Promise<void> {
  const running = inFlight.get(serverId);
  if (running) return running;
  useNewConversation.setState((s) => ({ busy: { ...s.busy, [serverId]: true } }));
  const run = work().finally(() => {
    inFlight.delete(serverId);
    useNewConversation.setState((s) => ({ busy: { ...s.busy, [serverId]: false } }));
  });
  inFlight.set(serverId, run);
  return run;
}

// Aceito, segue sem ceder a vez nem embrulhar a promessa: o toque repetido recebe a mesma do primeiro.
function afterAiConsent(work: () => Promise<void>): Promise<void> {
  if (hasAiConsent()) return work();
  return ensureAiConsent().then((ok) => (ok ? work() : undefined));
}

// Único caminho que cria. Só sai POST quando não há tentativa ou ela ainda é rascunho.
// O aviso da IA vem antes de criar: recusado, nada nasce e o texto fica no campo.
export function beginAttempt(serverId: string, input: NewConversationInput): Promise<void> {
  return afterAiConsent(() => exclusive(serverId, () => runCreate(serverId, input)));
}

// A criação e o input são ações separadas; só a sessão já gravada recebe este snapshot.
export function sendFirstInput(serverId: string, attemptId: string): Promise<void> {
  return afterAiConsent(() => exclusive(serverId, async () => {
    const attempt = useNewConversation.getState().attempts[serverId] ?? restoreAttempt(serverId);
    if (!attempt || attempt.id !== attemptId || attempt.phase !== 'created' || !attempt.sessionName) return;
    const server = serverById(serverId);
    if (!server) { setIssue(serverId, { kind: 'local', message: m.nova_conversa_servidor_ausente() }); return; }
    const sessionName = attempt.sessionName;
    const attaches = remainingAttachments(attempt);
    // Grava o upload no rascunho da sessão; removido na conversa antes do upload, não volta à lista.
    // `create`: só o upload pode criar o rascunho; sem ele na chegada da mídia, o anexo foi removido.
    let createdHere = false;
    const keep = (uploaded: DraftAttachment, create: boolean): boolean => {
      try {
        const draft = readDraft(serverId, sessionName);
        if (!draft && !create) return true;
        if (!draft) {
          writeDraft(serverId, sessionName, { version: 1, text: attempt.text, revision: 1, transcript: null, attachments: [uploaded], submission: null });
          createdHere = true;
          return true;
        }
        const has = draft.attachments.some((a) => a.uri === uploaded.uri);
        // O rascunho que este envio criou recebe os anexos seguintes; o que a pessoa tirou não volta.
        if (has || (create && createdHere)) {
          writeDraft(serverId, sessionName, { ...draft, attachments: has ? draft.attachments.map((a) => (a.uri === uploaded.uri ? uploaded : a)) : [...draft.attachments, uploaded] });
        }
        return true;
      } catch {
        setIssue(serverId, { kind: 'local', message: m.nova_conversa_salvar_erro() });
        return false;
      }
    };
    const uploadedFor = { serverId, name: sessionName, transcript: null };
    // Rascunho que não grava para na hora (o aviso já saiu do `keep`), sem esperar a mídia.
    const saveFailed = new Error('draft_save_failed');
    // Um por vez, na ordem da escolha; o que já subiu (e está pronto) não sobe de novo na repetição.
    const inserts: string[] = [];
    for (const attach of attaches) {
      const kept = uploadedCopy(attempt, attach);
      if (kept?.uploadedPath && !kept.uploadedMediaId && !(await uploadGone(server, sessionName, kept.uploadedPath))) {
        inserts.push(attachInsert(kept, kept.uploadedPath));
        continue;
      }
      const pending = kept && pendingMediaUpload(kept, uploadedFor);
      try {
        const fields = await uploadAttachment(server, sessionName, attach, (f) => {
          if (!keep({ ...withoutUpload(attach), ...f, uploadedFor }, f.uploadedFrames === undefined)) throw saveFailed;
        }, { pending });
        inserts.push(attachInsert({ ...withoutUpload(attach), ...fields }, fields.uploadedPath));
      } catch (cause) {
        if (cause === saveFailed) return;
        // Um anexo que falha segura a mensagem: a sessão existe, e os anexos seguem na tentativa e no
        // rascunho dela, para reenviar aqui ou na conversa.
        setIssue(serverId, { kind: 'local', message: m.nova_conversa_anexo_falhou({ erro: messageOf(cause) }) });
        return;
      }
    }
    const message = messageWith(attempt, inserts);
    const sentUris = new Set(attaches.map((a) => a.uri));
    const releaseAttachments = () => {
      if (!sentUris.size) return;
      try {
        const current = readDraft(serverId, sessionName);
        if (!current?.attachments.some((a) => sentUris.has(a.uri))) return;
        const attachments = current.attachments.filter((a) => !sentUris.has(a.uri));
        if (!current.text && !current.submission && !attachments.length) clearDraft(serverId, sessionName);
        else writeDraft(serverId, sessionName, { ...current, attachments });
      } catch { /* os anexos já foram; sobra só a prévia no rascunho */ }
    };
    let sending: FirstConversationAttempt | null;
    try { sending = apply(attempt, { type: 'send_begin' }); } catch {
      setIssue(serverId, { kind: 'local', message: m.nova_conversa_salvar_erro() });
      return;
    }
    if (!sending) return;
    setIssue(serverId, null);
    // Depois do `send_begin`, que recria o rascunho apagado. Com anexo ou menção o texto enviado difere do rascunho; a revisão explícita deixa o ACK limpar o campo.
    let draftRevision: number | undefined;
    if (message !== attempt.text) {
      try {
        const current = readDraft(serverId, sessionName);
        if (current && current.text.trim() === attempt.text.trim()) draftRevision = current.revision;
      } catch { /* sem revisão, o ACK só não limpa o campo */ }
    }

    // O catch da rede não pode interpretar uma falha posterior no disco como recusa do servidor.
    let posted = false;
    let acked = false;
    try {
      await submitConversationDraft(serverId, sessionName, message,
        async () => {
          posted = true;
          await sendInputForServer(server, sessionName, message);
          acked = true;
          releaseAttachments();
        }, draftRevision);
    } catch (cause) {
      if (!posted) {
        try { apply(sending, { type: 'send_rejected' }); } catch {
          setIssue(serverId, { kind: 'local', message: m.nova_conversa_resultado_salvar_erro() });
          return;
        }
        setIssue(serverId, { kind: 'local', message: messageOf(cause) });
        return;
      }
      if (acked) {
        try { apply(sending, { type: 'send_ok' }); } catch {
          setIssue(serverId, { kind: 'local', message: m.nova_conversa_resultado_salvar_erro() });
          return;
        }
        setIssue(serverId, { kind: 'local', message: messageOf(cause) });
        return;
      }
      // Mesmo portão do rascunho (`submitConversationDraft`): regras diferentes deixariam o envio recusado e incerto.
      const rejected = isInputRefusal(cause);
      try {
        if (!apply(sending, { type: rejected ? 'send_rejected' : 'send_unknown' })) return;
      } catch {
        setIssue(serverId, { kind: 'local', message: m.nova_conversa_resultado_salvar_erro() });
        return;
      }
      setIssue(serverId, rejected
        ? { kind: 'rejected', message: refusalOf(cause) }
        : { kind: 'unknown', message: m.nova_conversa_envio_incerto() });
      return;
    }
    try { apply(sending, { type: 'send_ok' }); } catch {
      setIssue(serverId, { kind: 'local', message: m.nova_conversa_resultado_salvar_erro() });
    }
  }));
}

// A rota lê sem consumir: sent não vira draft; sending/incerto exigem conferir antes de reenviar.
export function readFirstInput(serverId: string, name: string): FirstConversationAttempt | null {
  const attempt = useNewConversation.getState().attempts[serverId] ?? restoreAttempt(serverId);
  if (!attempt || attempt.sessionName !== name || attempt.phase === 'draft'
    || attempt.phase === 'creating' || attempt.phase === 'create_unknown') return null;
  return attempt;
}

// Finaliza somente o snapshot cujo ACK já foi gravado, nunca uma tentativa nova ou incerta.
export function confirmFirstInput(attemptId: string): void {
  const attempt = Object.values(useNewConversation.getState().attempts).find((a) => a.id === attemptId);
  if (attempt?.phase !== 'sent') return;
  try { persist(attempt); } catch {
    setIssue(attempt.serverId, { kind: 'local', message: m.nova_conversa_resultado_salvar_erro() });
    return;
  }
  discardAttempt(attempt.serverId, attemptId);
}

// Consulta lista e progresso do MESMO servidor e nome; nunca cria e nunca troca de nome.
export function recoverAttempt(serverId: string): Promise<void> {
  return exclusive(serverId, async () => {
    const attempt = useNewConversation.getState().attempts[serverId];
    if (!attempt || (attempt.phase !== 'create_unknown' && attempt.phase !== 'send_unknown')) return;
    const server = serverById(serverId);
    if (!server) { setIssue(serverId, { kind: 'local', message: m.nova_conversa_servidor_ausente() }); return; }
    const name = attempt.body.name;
    if (attempt.phase === 'send_unknown' && attempt.sessionName) {
      try {
        const events = await getHistory(attempt.sessionName, 120, undefined, 10000, server);
        // Histórico inclui fila, mas texto igual não identifica este POST.
        setIssue(serverId, { kind: 'unknown', message: m.nova_conversa_envio_incerto(), events });
      } catch (cause) {
        setIssue(serverId, { kind: 'recover_failed', message: m.nova_conversa_envio_conferir_erro({ erro: messageOf(cause) }) });
      }
      return;
    }
    try {
      const found = (await fetchSessionsForServer(server)).find((s) => s.name === name);
      if (found) {
        // A sessão volta com o caminho já expandido: "~" não tem com o que comparar aqui. Encaminhada, a pasta
        // é a do mesmo projeto na máquina da regra.
        const compatible = (attempt.body.cwd === NO_PROJECT_CWD || 'machine' in attempt.body || found.cwd === attempt.body.cwd)
          && (found.provider ?? 'claude') === (attempt.body.provider ?? 'claude');
        setIssue(serverId, compatible
          ? { kind: 'candidate', message: m.nova_conversa_candidata({ nome: name }), session: found }
          : { kind: 'conflict', message: m.nova_conversa_nome_conflito({ nome: name }) });
        return;
      }
      // Lista vazia não prova que falhou: a criação pode estar em curso ou a lista atrasada.
      const progress = await getCreationProgress(name, server);
      setIssue(serverId, progress.step
        ? { kind: 'in_progress', message: m.nova_conversa_criando() }
        : { kind: 'not_found', message: m.nova_conversa_nao_encontrada() });
    } catch (cause) {
      setIssue(serverId, { kind: 'recover_failed', message: m.nova_conversa_conferir_erro({ erro: messageOf(cause) }) });
    }
  });
}

// Ação explícita da pessoa depois de revisar a candidata: adota a sessão como criada.
export function adoptCandidate(serverId: string, attemptId: string): boolean {
  const issue = useNewConversation.getState().issues[serverId];
  const attempt = useNewConversation.getState().attempts[serverId];
  if (issue?.kind !== 'candidate' || attempt?.id !== attemptId) return false;
  let next: FirstConversationAttempt | null;
  try {
    retireDraft(serverId, issue.session.name);
    next = apply(attempt, { type: 'create_ok', sessionName: issue.session.name });
  } catch {
    setIssue(serverId, { kind: 'local', message: m.nova_conversa_salvar_erro() });
    return false;
  }
  if (!next) return false;
  resetCreatedChat(serverId, issue.session.name);
  setIssue(serverId, null);
  return true;
}

export function abandonUnknownAttempt(serverId: string, attemptId: string): boolean {
  if (inFlight.has(serverId)) return false;
  const attempt = useNewConversation.getState().attempts[serverId] ?? restoreAttempt(serverId);
  if (!attempt || attempt.id !== attemptId || attempt.phase !== 'send_unknown') return false;
  try {
    prefs.remove(KEY(serverId));
  } catch {
    setIssue(serverId, { kind: 'local', message: m.nova_conversa_salvar_erro() });
    return false;
  }
  useNewConversation.setState((s) => {
    const attempts = { ...s.attempts };
    delete attempts[serverId];
    return { attempts, issues: { ...s.issues, [serverId]: null } };
  });
  return true;
}

// Descartar é sempre pedido explícito; nada aqui avisa o servidor nem apaga sessão remota.
export function discardAttempt(serverId: string, attemptId: string): void {
  if (inFlight.has(serverId)) return;
  const attempt = useNewConversation.getState().attempts[serverId];
  if (attempt?.id !== attemptId) return;
  prefs.remove(KEY(serverId));
  releaseVoice(serverId, attemptAttachments(attempt));
  useNewConversation.setState((s) => {
    const attempts = { ...s.attempts };
    delete attempts[serverId];
    return { attempts, issues: { ...s.issues, [serverId]: null } };
  });
}

export function _resetNewConversationForTests(): void {
  inFlight.clear();
  refusedNames.clear();
  useNewConversation.setState({ attempts: {}, issues: {}, busy: {} });
}
