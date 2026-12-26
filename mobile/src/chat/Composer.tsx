import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import * as Haptics from 'expo-haptics';
import { AccessibilityInfo, ActivityIndicator, Alert, AppState, Keyboard, Platform, Pressable, ScrollView, Text, View, type NativeSyntheticEvent, type TextInput, type TextInputKeyPressEventData } from 'react-native';
import type { NativeStackNavigationProp } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { broadcast, dictationParts, editDictationSegments, formatCountdown, formataErro, isAbortError, steerSession, podeEnviarSozinho, providerName, sendInputForServer, sideQuestionOf, slashMatches, slashTokenAt, replaceSlashToken, relimparDitado, estilosDitado, canUpdateQueueEdit, queueEditLeft, DELIVERY_STALLED, searchFiles, mentionQueryAt, insertSessionMention, removeSessionMention, isSubagent, modelMentionGroups, modelRefFrom, modelRefSpans, type ModelMention, type RankedSessionMention } from '@hangar/core';
import type { CommandInfo, DictationSegment, MotivoFim, Provider, QueueEdit, QueuePanel as QueuePanelModel, Server } from '@hangar/core';
import { ComposerActions, ComposerBox, ComposerInput, type FieldMark } from './ComposerField';
import { DraftSaveError, uploadAttachment, uploadGone, type UploadedFields } from '../stores/attachmentUpload';
import { Icon } from '../ui/Icon';
import * as m from '@hangar/core/src/paraglide/messages';
import { chatStore, filaCount as filaCountOf, submitConversationDraft, isSubmitting, settleDelivered } from '../stores/chat';
import { recoverLetteredPicks } from '../stores/letteredPicks';
import { abandonUnknownAttempt, attachInsert, confirmFirstInput, discardAttempt, firstInputMessage, readFirstInput, sendFirstInput, useNewConversation, withAttach } from '../stores/newConversation';
import { useSessions } from '../stores/sessions';
import { adoptRenamedDrafts, clearDraft, clearRecoverableDraft, dictationNumber, dictationVoice, draftOfAnotherSession, intactDictation, joinDrafts, joinedSegments, keepRecoverable, mergeAttachments, mergeDictations, mergeRecordings, readDraft, readRecoverableDraft, resolveDraftTranscript, removeDraftRecording, restoreDraftRecording, sameLifeOwner, segmentsOf, setVoiceAside, spansFor, pendingMediaUpload, recoveredSegments, reusableUploadPath, withDictationVersion, withoutUpload, writeDraft, clearDictation, readDictation, writeDictation, recoverDictation, applyReadyDictation, associateDictationTranscript, dictationAudioSaving, dictationOrganizing, organizingDictations, placeAfterSwap, type ConversationDraft, type DraftAttachment, type DictationDraft } from '../stores/drafts';
import { chatScreen, dictationAttachment, forgetDictations, lastDiscarded, newDictationId, reportPending, usePendingDictations, waitingDictations } from '../stores/pendingDictations';
import { voiceToSend } from '../stores/voiceRequest';
import { useServers } from '../stores/servers';
import { useAgentModels } from '../stores/agentModels';
import { useHandsFree } from '../stores/handsFree';
import { revealOnSend } from '../features/sessions/revealOnSend';
import { listedRows } from '../features/bench/listedSessions';
import { removeDraftAttachment, retainDraftAttachment } from './draftAttachments';
import { beginRecording, dictationFile, discardDictation, endRecording, keepDictation, parkVoice, releaseDictation, undoDiscard } from '../features/ditado/dictationAudio';
import { clearShared, sharedKey, useSharedIntake } from '../stores/sharedIntake';
import { useNavigation, useRouter } from 'expo-router';
import { DictationStyleMenu, useDictationStyleLabel } from '../features/ditado/EstiloPill';
import { useDictationOrganization } from '../features/ditado/dictationOrganization';
import { useDitado, type RecordingStop } from '../features/ditado/useDitado';
import { dictationStyleStore } from '../features/ditado/ditadoEstiloStore';
import { DictationError, dictationAudio, organizationIssue, runDictation, uploadName, type DictationSource } from '../features/ditado/dictationRun';
import { failureCode } from '../features/ditado/clientTiming';
import type { PiecesHandle } from '../features/ditado/livePieces';
import { toast } from '../ui/Toast';
import { withAlpha } from '../features/config/colors';
import { AudioChip } from './AudioChip';
import { DictationAudios, DictationNote, DictationRemoveCard } from './DictationAudios';
import { VoiceAttachments } from './VoiceAttachments';
import { CommandSheet, useSessionCommands } from './CommandSheet';
import { SessionSettingsButton } from './SessionSettings';
import { SideQuestionSheet } from './SideQuestionSheet';
import { SlashSuggest } from './SlashSuggest';
import { SessionMentionSuggest, useSessionMentionCandidates, type FileMentionState } from './SessionMentionSuggest';
import { useIdentities } from '../features/pair/identities';
import { QueuePanel } from './QueuePanel';
import { useReducedMotion } from 'react-native-reanimated';
import { flightRoute } from './SendFlight';
import { takeoff } from './sendFlight';
import { deliveryProvider, queueSendMode, type DeliveryFeedback, type QueueSendMode } from './queueDelivery';
import { useDeliveryMode, useQueueDelivery } from './useQueueDelivery';
import { fromPastedFile, readClipboard, type PickedAttachment } from '../ui/attachmentPicker';
import { AttachSheet } from '../ui/AttachSheet';

import { AttachmentPreview } from '../ui/AttachmentPreview';
import { ContextRefTray } from '../ui/ContextRefTray';
import { CiteReplyModal } from './CiteReplyModal';
import { OwnerAskBox, ownerAskOf } from './OwnerAskBox';
import { useComposerSend } from './composerSend';
import { ensureAiConsent, hasAiConsent, subscribeAiConsent } from '../features/aiConsent/aiConsent';
import { composeWithContextRefs, refsForMessage, splitContextRefs } from '@hangar/core';
import { addModelContextRef, addSessionContextRef, contextRefsKey, contextRefsSnapshot, reconcileSessionContextRefs, removeSentContextRefs, useContextRefsFor, type DraftContextRef } from '../stores/contextRefs';
import type { PastedFile } from '@mattermost/react-native-paste-input';

interface Props {
  serverId: string;
  name: string;
  draft?: string;
  // Texto devolvido pelo Parar/cancelar: entra antes do que já está no campo, nunca no lugar.
  returned?: { text: string };
  onReturnedAdopted?: () => void;
  settingsRequest?: { which: 'mode' | 'account' | 'usage'; n: number } | null;
  onSettingsRequestConsumed?: (n: number) => void;
  firstInputId?: string;
  firstInputSent?: boolean;
  sessionProvider?: string | null;
  // Claude/Codex sem terminal: a fila é do processo (dá para orientar) e pergunta pendente só sai pelo Parar.
  headless?: boolean;
  onStop?: () => void;
  stopping?: boolean;
  // Painel "Na fila", montado pela tela, que também esconde da conversa as mensagens dele.
  queuePanel: QueuePanelModel;
}

type PendingAttach = PickedAttachment;
type UploadPatch = Partial<Pick<DraftAttachment, 'uploadedPath' | 'uploadedFor' | 'uploadedMediaId' | 'uploadedFrames' | 'uploadedSpeech'>>;

// Como o PWA: os caminhos de todos os anexos numa linha só (o envio por terminal recusa quebra de linha).
const attachLine = (list: readonly PendingAttach[]) => list.map((a) => attachInsert(a, a.uploadedPath!)).join(' ');
const allUploaded = (list: readonly PendingAttach[]) => list.length > 0 && list.every((a) => a.uploadedPath);

// Texto que o envio atual produziria (citações, digitado e anexos já enviados), para comparar com o
// envio gravado no rascunho.
function composeForSend(typed: string, refs: readonly DraftContextRef[], attachments: readonly PendingAttach[]): string {
  const withRefs = composeWithContextRefs(refsForMessage(refs, typed), typed.trim());
  return allUploaded(attachments) ? withAttach(withRefs, attachLine(attachments)) : withRefs;
}

// O tamanho é só da prévia: fora do disco, para a comparação com o guardado não ver diferença.
const toDraftAttachments = (list: readonly PendingAttach[]): DraftAttachment[] => list.map(({ size: _size, ...a }) => a);
// O caminho que o upload em segundo plano grava não é mudança da pessoa nos anexos.
const sameAttachments = (a: readonly DraftAttachment[], b: readonly DraftAttachment[]) =>
  JSON.stringify(a.map(withoutUpload)) === JSON.stringify(b.map(withoutUpload));

// O campo é só um `/nome` sendo digitado (nem argumento nem outro texto): é ele que o comando
// escolhido substitui por inteiro. Espaço no fim não conta: a lista abre com o cursor antes dele.
const soComando = (texto: string) => {
  const t = texto.trimEnd();
  return slashTokenAt(t, t.length)?.whole === true;
};

const canSendTo = (serverId: string) => hasAiConsent(useServers.getState().servers.find((s) => s.id === serverId)?.baseUrl);

// Chamado depois que o rascunho largou a cópia: falhar aqui deixa só um arquivo órfão na pasta do app.
function dropCopy(uri: string): void {
  try { removeDraftAttachment(uri); } catch { /* sem perda de dado */ }
}

type DraftLoad = { draft: ConversationDraft | null; recoverable: ConversationDraft | null; dictation: DictationDraft | null; issue: string; blocked: boolean };

function adoptRenamed(serverId: string, name: string, transcript: string | null, life: string | null): boolean {
  try {
    const { rows, byServerRecord } = useSessions.getState();
    return adoptRenamedDrafts(serverId, name, transcript, life,
      [...rows.filter((row) => row.serverId === serverId), ...byServerRecord?.[serverId] ?? []].map((row) => row.name));
  } catch (e) {
    reportPending('renamed_draft_unread', 'aviso', e);
    return false;
  }
}

function loadDraft(serverId: string, name: string, transcript: string | null, life: string | null): DraftLoad {
  adoptRenamed(serverId, name, transcript, life);
  let resolved: ReturnType<typeof resolveDraftTranscript>;
  try {
    resolved = resolveDraftTranscript(serverId, name, transcript, life);
  } catch (e) {
    const issue = e instanceof Error ? e.message : m.draft_read_error();
    // Formato inválido não tem o que salvar; falha de leitura bloqueia gravar para não apagar o guardado.
    return { draft: null, recoverable: null, dictation: null, issue, blocked: issue !== m.draft_invalid() };
  }
  try {
    const recoverable = resolved.recoverable
      ? keepRecoverable(serverId, name, resolved.recoverable)
      : readRecoverableDraft(serverId, name);
    const dictation = transcript === null ? readDictation(serverId, name)
      : associateDictationTranscript(serverId, name, transcript);
    return { draft: resolved.draft, recoverable, dictation, issue: '', blocked: false };
  } catch (e) {
    // Com o antigo ainda só na chave principal, gravar o texto novo o apagaria.
    return { draft: resolved.draft, recoverable: null, dictation: null, issue: e instanceof Error ? e.message : m.draft_read_error(), blocked: true };
  }
}

const VERSION_KEYS = ['cru', 'limpar', 'prosa', 'briefing'];
const versionOptions = () => [{ value: 'cru', label: m.composer_ditado_cru() },
  ...estilosDitado().map((e) => ({ value: e.valor as string, label: e.rotulo }))];

// Mesmo teto da transcrição no core; expirar desarma só o envio, nunca o ditado.
const VOICE_SEND_TIMEOUT_MS = 300_000;
type VoiceSendIntent = { mode: 'send' | 'steer'; draft: ConversationDraft; server: Server; recipients: string;
  generation: number; dictationId: string | null; cancelled: boolean; stopping: boolean;
  /** Pedido com o cru já no campo: só falta o organizado. */
  inField: boolean;
  /** Ditados que já estavam sendo organizados na hora do pedido. */
  organizing: string[] };
/** O áudio é de outra sessão que teve este nome. Um /clear troca o transcript e mantém a vida: continua a mesma. */
const fromAnotherSession = (owner: { transcript: string | null; life?: string }, transcript: string | null, life: string | null) =>
  draftOfAnotherSession(owner, transcript, life) && !(owner.life && life && sameLifeOwner(owner.life, life));
/** A conversa em que a gravação começou. */
const targetOwner = ({ snapshot }: { snapshot: ConversationDraft }) =>
  ({ transcript: snapshot.transcript, ...(snapshot.life ? { life: snapshot.life } : {}) });
// O que o rascunho sabe dos ditados que estão no campo.
type DictatedDraft = Pick<ConversationDraft, 'text' | 'recordings' | 'spans' | 'dictations'>;
const dictatedOf = (draft: ConversationDraft | null): DictatedDraft | null =>
  (draft && (draft.recordings?.length || draft.spans) ? draft : null);


export function Composer({ serverId, name, draft, returned, onReturnedAdopted, settingsRequest, onSettingsRequestConsumed, firstInputId, firstInputSent = false, sessionProvider, headless = false, onStop, stopping = false, queuePanel: queueList }: Props) {
  const { theme } = useUnistyles();
  const navigation = useNavigation<NativeStackNavigationProp<Record<string, object | undefined>>>();
  const inputRef = useRef<TextInput>(null);
  const restoreFocus = useRef(false);
  const stopRecordingRef = useRef<() => void>(() => {});
  const voiceSendRef = useRef<VoiceSendIntent | null>(null);
  const voiceSendTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const mountedRef = useRef(true);
  const [error, setError] = useState('');
  const addError = useCallback((issue: string) =>
    setError((current) => (!current ? issue : current.includes(issue) ? current : `${current} · ${issue}`)), []);
  const [waitingVoiceSend, setWaitingVoiceSend] = useState(false);
  const deferVoiceSendRef = useRef<(mode: VoiceSendIntent['mode']) => boolean>(() => false);
  const cancelVoiceSend = useCallback((notify = true) => {
    const intent = voiceSendRef.current;
    const pending = intent && !intent.cancelled;
    // Conserva a intenção cancelada para não rearmar o autoenvio nesta gravação.
    if (intent) intent.cancelled = true;
    if (voiceSendTimerRef.current !== null) {
      clearTimeout(voiceSendTimerRef.current);
      voiceSendTimerRef.current = null;
    }
    if (!mountedRef.current) return;
    setWaitingVoiceSend(false);
    if (notify && pending) setError((current) => current || m.composer_voice_send_cancelled());
  }, []);
  useEffect(() => {
    const blur = navigation.addListener('blur', () => {
      restoreFocus.current = true;
      cancelVoiceSend();
      // Outra conversa empilhada por cima com o microfone aberto: para e transcreve para esta.
      stopRecordingRef.current();
    });
    const appeared = navigation.addListener('transitionEnd', ({ data }) => {
      if (data.closing || !navigation.isFocused() || !restoreFocus.current) return;
      restoreFocus.current = false;
      // O foco do leitor volta depois da animação, sem abrir o teclado.
      if (inputRef.current) AccessibilityInfo.sendAccessibilityEvent(inputRef.current, 'focus');
    });
    return () => { blur(); appeared(); };
  }, [navigation, cancelVoiceSend]);
  const chat = chatStore(serverId, name);
  const pending = chat.use((s) => s.pending);
  const reducedMotion = useReducedMotion();
  // O envio feito com a sessão trabalhando nasce no painel "Na fila", até a entrada do servidor aparecer nele.
  const queueLocals = useMemo(() => pending.filter((p) => p.queue), [pending]);
  const events = chat.use((s) => s.events);
  const draftUpdate = chat.use((s) => s.draftUpdate);
  const state = chat.use((s) => s.stateEvent?.state ?? 'idle');
  const deliveryStalled = chat.use((s) => s.stateEvent?.problema === DELIVERY_STALLED);
  const detectedProvider = useSessions((s) => {
    const byServer = s.byServerRecord?.[serverId];
    if (byServer) {
      const hit = byServer.find((x) => x.name === name);
      if (hit?.provider) return hit.provider;
    }
    return (s.rows.find((x) => x.serverId === serverId && x.name === name)?.provider ?? null) as string | null;
  });
  const provider = sessionProvider ?? detectedProvider;
  // O subagente está no grupo de quem o abriu, mas não é destino de "mandar também" nem manda ao grupo: `listedRows` o tira.
  const pairPeers = useSessions((s) => {
    const byServer = listedRows(s.byServerRecord?.[serverId]);
    return byServer?.find((x) => x.name === name)?.pair_peers
      ?? listedRows(s.rows).find((x) => x.serverId === serverId && x.name === name)?.pair_peers ?? null;
  });
  const subagent = useSessions((s) => {
    const row = s.byServerRecord?.[serverId]?.find((x) => x.name === name) ?? s.rows.find((x) => x.serverId === serverId && x.name === name);
    return !!row && isSubagent(row);
  });
  const pairPeersKey = pairPeers?.join('\u0000') ?? '';
  const replySuggested = useSessions((s) => !!ownerAskOf(s, serverId, name)?.replies?.length);
  const isCodex = provider === 'codex';
  const isClaude = !provider || provider === 'claude';
  const isAgy = provider === 'antigravity';
  const filaCount = filaCountOf({ events, pending }, provider);
  // Um seletor por campo: objeto novo por render faz o zustand renderizar sem parar.
  const queueEdit = chat.use((s) => s.queueEdit) ?? null;
  const queueBusy = chat.use((s) => s.queueBusy) ?? false;
  const queueError = chat.use((s) => s.queueError) ?? null;
  const deliveryFeedback = chat.use((s) => s.deliveryFeedback) ?? null;
  const editing = queueEdit !== null;
  // Citações da bandeja: entram na frente do texto só no envio, e comando de barra não as leva.
  const refsKey = contextRefsKey(serverId, name);
  const refs = useContextRefsFor(refsKey);

  const [sendToPair, setSendToPair] = useState(false);
  useEffect(() => {
    setSendToPair(false);
  }, [pairPeersKey]);

  // O Composer remonta por rota (key): a origem da montagem é o destino de toda gravação dele.
  const origin = useRef({ serverId, name }).current;
  // Snapshot de boot mantém `loaded: false` no bucket: ignoramos `jsonl`/`lifecycle_id` até a lista
  // ao vivo confirmar a identidade atual, evitando falsos resets de rascunho/anexo na abertura fria.
  const transcript = useSessions((s) => {
    const bucket = s.byServer?.find((b) => b.server.id === origin.serverId);
    if (bucket && !bucket.loaded) return null;
    return (s.byServerRecord?.[origin.serverId]?.find((x) => x.name === origin.name)?.jsonl
      ?? s.rows.find((x) => x.serverId === origin.serverId && x.name === origin.name)?.jsonl) || null;
  });
  const transcriptRef = useRef(transcript);
  // A vida separa sessões de mesmo nome que não têm transcript (Antigravity) ou ainda não o têm.
  const life = useSessions((s) => {
    const bucket = s.byServer?.find((b) => b.server.id === origin.serverId);
    if (bucket && !bucket.loaded) return null;
    return (s.byServerRecord?.[origin.serverId]?.find((x) => x.name === origin.name)?.lifecycle_id
      ?? s.rows.find((x) => x.serverId === origin.serverId && x.name === origin.name)?.lifecycle_id) || null;
  });
  const lifeRef = useRef(life);
  /** De qual conversa é o áudio que espera fora do rascunho. */
  const voiceOwner = useCallback(() => ({ transcript: transcriptRef.current, ...(lifeRef.current ? { life: lifeRef.current } : {}) }), []);
  const identifiedRef = useRef(transcript !== null || life !== null);
  const rereadRef = useRef(() => {});
  const [boot] = useState(() => loadDraft(origin.serverId, origin.name, transcript, life));
  const draftRef = useRef<ConversationDraft | null>(boot.draft);
  const blockedRef = useRef(boot.blocked);
  const [readBlocked, setReadBlocked] = useState(boot.blocked);
  const [draftIssue, setDraftIssue] = useState(boot.issue);
  const [recoverable, setRecoverable] = useState(boot.recoverable);
  const [dictation, setDictation] = useState(boot.dictation);
  const [submission, setSubmission] = useState(boot.draft?.submission ?? null);
  const [dictated, setDictated] = useState(() => dictatedOf(boot.draft));
  const syncDictated = useCallback((value: ConversationDraft | null) => setDictated(dictatedOf(value)), []);
  // Tirar um ditado: o que está para sair e o que acabou de sair, que dá para desfazer até o texto mudar.
  const [removing, setRemoving] = useState<string | null>(null);
  const [removed, setRemoved] = useState<{ before: ConversationDraft; text: string; number: number | null; withText: boolean } | null>(null);
  // Duração da gravação que parou sozinha no limite.
  const [limitStop, setLimitStop] = useState<number | null>(null);
  const [playing, setPlaying] = useState<string | null>(null);
  // O menu de versão continua no último ouvido: o áudio pode acabar com o menu aberto.
  const [heard, setHeard] = useState<string | null>(null);
  // Cada pedido de versão, gravação, envio e edição da fila avança: a versão que volta depois deles não serve mais.
  const versionRequestRef = useRef(0);
  const closeDictation = useCallback(() => {
    setRemoving(null);
    setRemoved(null);
    setLimitStop(null);
    setPlaying(null);
  }, []);
  const [pendingAttachments, setPendingAttachmentsState] = useState<PendingAttach[]>(boot.draft?.attachments ?? []);
  // Colar ou escolher vários chega em paralelo: cada um acrescenta à lista mais nova, nunca à do render.
  const attachmentsRef = useRef(pendingAttachments);
  const setPendingAttachments = useCallback((next: PendingAttach[]) => {
    attachmentsRef.current = next;
    setPendingAttachmentsState(next);
  }, []);
  // Rascunho guardado é mais novo que o texto de handoff/cancelamento que a rota ainda carrega.
  const adoptedDraftRef = useRef(draft);
  const [text, setText] = useState(() => boot.draft?.text ?? (firstInputSent ? '' : draft ?? ''));
  const textRef = useRef(text);
  useEffect(() => {
    textRef.current = text;
  }, [text]);

  // Só texto novo avança a revisão: é ela que decide se o ACK pode limpar o campo.
  const persistDraft = useCallback((patch: { text?: string; attachments?: readonly PendingAttach[]; recordings?: ConversationDraft['recordings'];
    /** Sem eles, os trechos dos ditados seguem a mudança do texto como edição da pessoa. */
    segments?: DictationSegment[]; dictations?: ConversationDraft['dictations'] }): boolean => {
    if (blockedRef.current) return false;
    // Em edição o campo tem o texto da fila, não o rascunho: o guardado continua o de antes da edição.
    if (patch.text !== undefined && patch.attachments === undefined && chat.use.getState().queueEdit) return true;
    let current: ConversationDraft | null;
    try { current = readDraft(origin.serverId, origin.name) ?? draftRef.current; } catch (e) {
      // Formato inválido não tem o que salvar: a edição nova grava por cima, como no boot.
      if (!(e instanceof Error && e.message === m.draft_invalid())) {
        setDraftIssue(e instanceof Error ? e.message : m.draft_read_error());
        return false;
      }
      current = draftRef.current;
    }
    if (current && draftOfAnotherSession(current, transcriptRef.current, lifeRef.current)) current = draftRef.current;
    const base: ConversationDraft = current
      ?? { version: 1, text: '', revision: 0, transcript: transcriptRef.current, attachments: [], submission: null };
    const value: ConversationDraft = {
      ...base,
      transcript: base.transcript ?? transcriptRef.current,
      ...(!base.life && lifeRef.current ? { life: lifeRef.current } : {}),
      ...(patch.text !== undefined ? { text: patch.text, revision: base.revision + 1,
        ...spansFor(patch.text, patch.segments ?? editDictationSegments(base.text, patch.text, segmentsOf(base))) } : {}),
      ...(patch.dictations !== undefined ? { dictations: patch.dictations } : {}),
      ...(patch.attachments !== undefined ? { attachments: toDraftAttachments(patch.attachments) } : {}),
      ...(patch.recordings !== undefined ? { recordings: patch.recordings } : {}),
    };
    try {
      if (!value.text && !value.attachments.length && !value.recordings?.length && !value.submission) clearDraft(origin.serverId, origin.name);
      else writeDraft(origin.serverId, origin.name, value);
    } catch (e) {
      setDraftIssue(e instanceof Error ? e.message : m.draft_write_error());
      return false;
    }
    if (patch.attachments !== undefined && voiceSendRef.current
      && !sameAttachments(value.attachments, voiceSendRef.current.draft.attachments)) cancelVoiceSend();
    draftRef.current = value;
    syncDictated(value);
    if (patch.text !== undefined && patch.text !== base.text) {
      setRemoving(null);
      setRemoved(null);
    }
    setSubmission(value.submission);
    setDraftIssue('');
    return true;
  }, [origin, chat, cancelVoiceSend, syncDictated]);
  const persistText = useCallback((next: string) => persistDraft({ text: next }), [persistDraft]);

  // Cada anexo sobe assim que entra no campo; o Enviar só espera o que ainda está no ar. A chave é a
  // uri: anexo removido sai do mapa e o resultado que chegar depois não volta para a lista.
  const uploadsRef = useRef(new Map<string, Promise<UploadedFields>>());
  // A espera dos quadros e da fala do vídeo para quando o anexo sai do mapa ou a tela fecha.
  const abortsRef = useRef(new Map<string, AbortController>());
  const failedUploadsRef = useRef(new Set<string>());
  const dropUpload = useCallback((uri?: string) => {
    for (const [key, abort] of abortsRef.current) {
      if (uri !== undefined && key !== uri) continue;
      abort.abort();
      abortsRef.current.delete(key);
      uploadsRef.current.delete(key);
    }
    if (uri === undefined) uploadsRef.current.clear();
    else uploadsRef.current.delete(uri);
  }, []);
  useEffect(() => () => dropUpload(), [dropUpload]);
  const recordUpload = useCallback((uri: string, patch: UploadPatch): boolean => {
    // Desmontado, a lista em memória é velha: gravá-la apagaria o que outra montagem pôs no rascunho.
    if (!mountedRef.current) return true;
    const list = attachmentsRef.current;
    const current = list.find((a) => a.uri === uri);
    if (!current || (Object.keys(patch) as (keyof UploadPatch)[])
      .every((key) => JSON.stringify(current[key]) === JSON.stringify(patch[key]))) return true;
    const next = list.map((a) => (a.uri === uri ? { ...a, ...patch } : a));
    if (!persistDraft({ attachments: next })) return false;
    setPendingAttachments(next);
    return true;
  }, [persistDraft, setPendingAttachments]);
  const startUpload = useCallback((attach: PendingAttach): Promise<UploadedFields> => {
    const running = uploadsRef.current.get(attach.uri);
    if (running) return running;
    const target = { serverId: origin.serverId, name: origin.name, transcript: transcriptRef.current };
    const abort = new AbortController();
    // O corpo só lê `upload` depois do primeiro await, quando ele já foi atribuído.
    let upload!: Promise<UploadedFields>;
    upload = (async () => {
      const server = useServers.getState().servers.find((s) => s.id === origin.serverId);
      if (!server) throw new Error(m.chat_servidor_removido());
      return uploadAttachment(server, origin.name, attach, (fields) => {
        // Caminho sem gravar no rascunho: esperar a mídia faria o app fechado subir o vídeo de novo.
        if (uploadsRef.current.get(attach.uri) === upload && !recordUpload(attach.uri, { ...fields, uploadedFor: target })) {
          throw new DraftSaveError(m.draft_write_error());
        }
      }, { pending: pendingMediaUpload(attach, target), signal: abort.signal });
    })();
    uploadsRef.current.set(attach.uri, upload);
    abortsRef.current.set(attach.uri, abort);
    // Falhou, sai do mapa: o próximo pedido sobe de novo em vez de repetir o erro.
    upload.catch(() => {
      if (uploadsRef.current.get(attach.uri) !== upload) return;
      uploadsRef.current.delete(attach.uri);
      abortsRef.current.delete(attach.uri);
    });
    return upload;
  }, [origin, recordUpload]);

  // ACK do primeiro input depois do handoff: some o texto entregue, nunca uma edição nova.
  useEffect(() => {
    const handoff = adoptedDraftRef.current;
    if (!firstInputSent || !handoff || textRef.current.trim() !== handoff.trim()) return;
    adoptedDraftRef.current = undefined;
    if (persistText('')) setText('');
  }, [firstInputSent, persistText]);

  useEffect(() => {
    if ((draftRef.current?.text ?? '') !== text) persistText(text);
  }, [text, persistText]);

  useEffect(() => {
    if (blockedRef.current) return;
    try {
      setDictation(readDictation(origin.serverId, origin.name));
      const latest = readDraft(origin.serverId, origin.name);
      const prior = draftRef.current;
      // Envio incerto dado por entregue: o erro da queda sai da tela.
      const delivered = prior?.submission?.status === 'unknown' && !latest?.submission;
      if (delivered) setError((current) => (current === m.chat_envio_incerto() ? '' : current));
      if (!latest) {
        setPendingAttachments([]);
        syncDictated(null);
        // A entrega deixou o rascunho vazio e o apagou: o aviso sai, e o texto devolvido também se ninguém o mexeu.
        if (delivered && prior) {
          if (textRef.current === prior.text) {
            textRef.current = '';
            setText('');
          }
          draftRef.current = null;
          setSubmission(null);
        }
        return;
      }
      if (draftOfAnotherSession(latest, transcriptRef.current, lifeRef.current)) return;
      const unchanged = textRef.current === (draftRef.current?.text ?? '');
      draftRef.current = latest;
      syncDictated(latest);
      setSubmission(latest.submission);
      setPendingAttachments(latest.attachments.map((a) => ({ ...a, size: attachmentsRef.current.find((c) => c.uri === a.uri)?.size })));
      if (unchanged) {
        textRef.current = latest.text;
        setText(latest.text);
        // Só o organizado muda o texto sem avançar a revisão: o cursor da pessoa não sai do lugar, e o Desfazer de outro
        // ditado continua valendo, já com o texto trocado.
        if (prior && latest.revision === prior.revision && latest.text !== prior.text) {
          const at = selectionRef.current;
          if (at) setSelection({ start: placeAfterSwap(at.start, prior, latest), end: placeAfterSwap(at.end, prior, latest) });
          const swapped = (latest.dictations ?? []).filter((d) => {
            const old = prior.dictations?.find((p) => p.id === d.id);
            return old && old.versions[old.applied] !== d.versions[d.applied];
          });
          setRemoved((current) => (current?.text === prior.text ? { ...current, text: latest.text,
            before: swapped.reduce((before, d) => withDictationVersion(before, d.id, d.applied, d.versions[d.applied]!, d.issue), current.before) }
            : current));
        }
      }
    } catch (e) {
      setDraftIssue(e instanceof Error ? e.message : m.draft_read_error());
    }
  }, [draftUpdate, origin, setPendingAttachments, syncDictated]);

  const handleRecoverSubmission = useCallback(() => {
    if (isSubmitting(origin.serverId, origin.name) || !submission
      || (submission.status !== 'rejected' && submission.status !== 'unknown')) return;
    // Os anexos continuam no rascunho com o caminho enviado: devolver só o texto evita citá-los duas vezes.
    // Um anexo novo, mesmo já enviado em segundo plano, não está no texto recusado.
    const uploaded = pendingAttachments.filter((a) => a.uploadedPath && submission.text.includes(attachInsert(a, a.uploadedPath)));
    const insert = uploaded.length ? attachLine(uploaded) : null;
    const withoutAttachment = insert && submission.text.endsWith(insert)
      ? submission.text.slice(0, -insert.length).replace(/ — $/, '') : submission.text;
    // As citações não voltam ao campo: continuam na bandeja, que só esvazia quando o envio dá certo.
    const cited = splitContextRefs(withoutAttachment)?.typed ?? withoutAttachment;
    // Os trechos dos ditados contam posições no texto como saiu do campo, com os espaços das pontas.
    const sent = submission.typed?.trim() === cited.trim() ? submission.typed : cited;
    const untouched = textRef.current.trim() === sent.trim();
    const next = untouched ? textRef.current : joinDrafts(textRef.current, sent);
    try {
      const latest = readDraft(origin.serverId, origin.name);
      if (!latest?.submission || (latest.submission.status !== 'rejected' && latest.submission.status !== 'unknown')) return;
      const value = { ...latest, text: next, revision: latest.revision + 1, submission: null,
        ...(untouched ? {} : spansFor(next, recoveredSegments(latest, sent, next))) };
      writeDraft(origin.serverId, origin.name, value);
      draftRef.current = value;
      syncDictated(value);
      textRef.current = next;
      setText(next);
      setSubmission(null);
      setDraftIssue('');
      // As letras do envio voltam com o texto dele: sem elas, o próximo toque poria a resposta de novo.
      recoverLetteredPicks(origin.serverId, origin.name, latest.submission.text);
    } catch (e) {
      setDraftIssue(e instanceof Error ? e.message : m.draft_write_error());
    }
  }, [submission, origin, pendingAttachments, syncDictated]);

  // A pessoa viu a mensagem na conversa: mesma limpeza da confirmação automática.
  const handleSubmissionArrived = useCallback(() => {
    if (isSubmitting(origin.serverId, origin.name)) return;
    try {
      const latest = readDraft(origin.serverId, origin.name);
      if (latest?.submission?.status !== 'unknown') return;
      settleDelivered(origin.serverId, origin.name, latest);
    } catch (e) {
      setDraftIssue(e instanceof Error ? e.message : m.draft_write_error());
    }
  }, [origin]);

  // null → caminho é a primeira confirmação (Codex iniciando); caminho → outro, ou outra vida no nome, é sessão recriada.
  useEffect(() => {
    transcriptRef.current = transcript;
    lifeRef.current = life;
    const known = draftRef.current;
    if ((transcript === null && life === null) || blockedRef.current) return;
    // A conversa abriu antes de a lista dizer quem ela é: só agora dá para achar o que ficou no nome antigo.
    const late = !identifiedRef.current;
    identifiedRef.current = true;
    if (late && adoptRenamed(origin.serverId, origin.name, transcript, life)) { rereadRef.current(); return; }
    try {
      if (transcript !== null) {
        setDictation(associateDictationTranscript(origin.serverId, origin.name, transcript));
        const target = recordingTargetRef.current;
        if (target?.snapshot.transcript === null) {
          target.snapshot = { ...target.snapshot, transcript };
        }
      }
      if (!known || ((transcript === null || known.transcript === transcript) && (life === null || known.life === life))) return;
      const { draft: kept, recoverable: old } = resolveDraftTranscript(origin.serverId, origin.name, transcript, life);
      if (old) {
        // Gravação que falhou deixou o campo à frente do guardado: conservar o que está na tela.
        const latest = draftRef.current?.text === textRef.current ? old : { ...old, text: textRef.current };
        const kept = keepRecoverable(origin.serverId, origin.name, latest);
        draftRef.current = null;
        syncDictated(null);
        setSubmission(null);
        setRecoverable(kept);
        // Upload no ar é da sessão que morreu: o anexo recuperado sobe de novo para a recriada.
        dropUpload();
        setPendingAttachments([]);
        setText('');
      } else {
        draftRef.current = kept ?? (draftRef.current && { ...draftRef.current, transcript: transcript ?? draftRef.current.transcript,
          ...(life ? { life } : {}) });
      }
    } catch (e) {
      // Sem onde conservar o antigo, gravar o texto novo o apagaria.
      blockedRef.current = true;
      setReadBlocked(true);
      setDraftIssue(e instanceof Error ? e.message : m.draft_read_error());
    }
  }, [transcript, life, origin, setPendingAttachments, syncDictated]);

  // Aceito o aviso com anexo já no campo, o efeito abaixo roda de novo e sobe o que esperava.
  const aiConsented = useSyncExternalStore(subscribeAiConsent, hasAiConsent);
  useEffect(() => {
    // Sem o aceite do aviso da IA nada sobe; o Enviar pergunta de novo.
    if (!aiConsented) return;
    const target = { serverId: origin.serverId, name: origin.name, transcript: transcriptRef.current };
    for (const a of pendingAttachments) {
      // A falha fica para o Enviar, que tenta de novo e mostra o motivo; aqui não sobe o mesmo arquivo de novo.
      if (!reusableUploadPath(a, target) && !failedUploadsRef.current.has(a.uri)) {
        // Cancelado (anexo removido, tela fechada) não é falha: voltando ao rascunho, sobe de novo.
        startUpload(a).catch((e: unknown) => { if (!isAbortError(e)) failedUploadsRef.current.add(a.uri); });
      }
    }
  }, [pendingAttachments, origin, startUpload, aiConsented]);

  const handleRecoverDraft = useCallback(() => {
    if (!recoverable) return;
    const next = joinDrafts(textRef.current, recoverable.text);
    // O upload antigo foi para a sessão que morreu: a recriada recebe o arquivo, nunca o caminho.
    const adopted = recoverable.attachments.length
      ? mergeAttachments(attachmentsRef.current, recoverable.attachments.map(withoutUpload)) : undefined;
    if (!persistDraft({ text: next, ...(adopted ? { attachments: adopted } : {}),
      segments: joinedSegments(draftRef.current, recoverable, next), dictations: mergeDictations(draftRef.current ?? {}, recoverable),
      recordings: mergeRecordings(draftRef.current?.recordings, recoverable.recordings) })) return;
    try {
      clearRecoverableDraft(origin.serverId, origin.name);
    } catch (e) {
      setDraftIssue(e instanceof Error ? e.message : m.draft_clear_error());
    }
    if (adopted) setPendingAttachments(adopted);
    setRecoverable(null);
    setText(next);
    setSelection({ start: next.length, end: next.length });
  }, [recoverable, persistDraft, origin, setPendingAttachments]);

  const handleDiscardDraft = useCallback(() => {
    const alone = (recoverable?.attachments ?? []).filter((a) => !attachmentsRef.current.some((c) => c.uri === a.uri));
    const spoken = alone.filter((a) => a.voiceId);
    const ids = spoken.map((a) => a.voiceId!);
    // A fala apagada volta pelo Desfazer, como anexo da mensagem desta conversa. Guardada antes de sair do rascunho.
    if (!spoken.every((a) => parkVoice(a, origin.serverId, origin.name, voiceOwner()))) {
      forgetDictations(ids);
      setDraftIssue(m.draft_write_error());
      return;
    }
    try {
      // Nada gravado desde a recriação: a chave principal ainda é o antigo e o reofereceria. Sai primeiro: falhando qualquer uma, o
      // recuperável continua com o áudio.
      if (!draftRef.current) clearDraft(origin.serverId, origin.name);
      clearRecoverableDraft(origin.serverId, origin.name);
    } catch (e) {
      forgetDictations(ids);
      setDraftIssue(e instanceof Error ? e.message : m.draft_clear_error());
      return;
    }
    for (const id of ids) discardDictation(id);
    for (const a of alone) if (!a.voiceId) dropCopy(a.uri);
    setRecoverable(null);
  }, [origin, recoverable, voiceOwner]);

  const handleRereadDraft = useCallback(() => {
    const load = loadDraft(origin.serverId, origin.name, transcriptRef.current, lifeRef.current);
    setDraftIssue(load.issue);
    if (load.blocked) return;
    // Texto igual ao último guardado não foi digitado no bloqueio: se for de sessão morta, já está no recuperável.
    const typed = textRef.current === (draftRef.current?.text ?? '') ? '' : textRef.current;
    blockedRef.current = false;
    setReadBlocked(false);
    draftRef.current = load.draft;
    syncDictated(load.draft);
    setSubmission(load.draft?.submission ?? null);
    setPendingAttachments(load.draft?.attachments ?? []);
    setRecoverable(load.recoverable);
    setDictation(load.dictation);
    // O que a pessoa digitou enquanto a leitura falhava fica depois do guardado.
    const next = joinDrafts(load.draft?.text ?? '', typed);
    // Sem rascunho desta sessão, o que restou na chave é da outra e já está no recuperável.
    if (typed || !load.draft) persistText(next);
    textRef.current = next;
    setText(next);
  }, [origin, persistText, setPendingAttachments, syncDictated]);
  rereadRef.current = handleRereadDraft;
  const [sending, setSending] = useState(false);
  const sendingRef = useRef(false);
  const ignoreDismissChangesRef = useRef(false);
  // O envio pedido pelo "Enviar respostas" das letras: só ele lê se a mensagem saiu.
  const sentOkRef = useRef(false);
  const [uploading, setUploading] = useState(false);
  const steeringRef = useRef(false);
  const [steering, setSteering] = useState(false);
  // Aviso do painel da fila (a mensagem em edição saiu dela); some sozinho.
  const [queueNotice, setQueueNotice] = useState<string | null>(null);
  const [transcribing, setTranscribing] = useState(false);
  const transcribingRef = useRef(false);
  const activeRef = useRef(AppState.currentState === 'active');
  const activityGenerationRef = useRef(0);
  const recordingTargetRef = useRef<{ server: Server; snapshot: ConversationDraft; generation: number; estilo?: string } | null>(null);
  const micStartingRef = useRef(false);
  const [micStarting, setMicStarting] = useState(false);
  const [undo, setUndo] = useState<{ before: string; raw: string; revision: number } | null>(null);
  const [revising, setRevising] = useState<string | null>(null);
  // A transcrição que falhou está sendo repetida, sozinha ou a pedido.
  const [repeating, setRepeating] = useState(false);
  // O áudio desta conversa que não está no rascunho: o que ficou pela metade, o sem fala e o apagado com o Desfazer valendo.
  const parked = usePendingDictations();
  const screen = chatScreen(origin.serverId, origin.name);
  const waiting = useMemo(() => waitingDictations(parked, screen), [parked, screen]);
  const deleted = lastDiscarded(parked, screen);
  /** A transcrição em curso; apagar o áudio dela a encerra aqui, e a resposta que chegar depois não serve a ninguém. */
  const jobRef = useRef<{ id: string; cut: () => void } | null>(null);
  const [autoN, setAutoN] = useState<number | null>(null);
  const [attachMenuOpen, setAttachMenuOpen] = useState(false);
  const [focado, setFocado] = useState(false);
  const [styleMenuOpen, setStyleMenuOpen] = useState(false);
  const styleServer = useServers((s) => s.servers.find((x) => x.id === origin.serverId) ?? null);
  const supportsDelivery = deliveryProvider(provider);
  // Lê o Jev mesmo parado e sem fila: o toque longo no Enviar escolhe o modo a qualquer momento.
  const delivery = useQueueDelivery(styleServer ?? undefined, supportsDelivery);
  // O envio decide o modo depois do upload: lê o modo e o Jev desta hora, não os do render que começou o envio.
  const deliveryRef = useRef(delivery);
  deliveryRef.current = delivery;
  const modeMenu = useMemo(() => supportsDelivery && !editing ? { delivery: { mode: delivery.mode, status: delivery.status, help: delivery.help },
    onPick: useDeliveryMode.getState().setMode } : undefined, [supportsDelivery, editing, delivery.mode, delivery.status, delivery.help]);
  const deliveryTiming = useCallback((message: string) => {
    const live = chat.use.getState();
    const { mode, status } = deliveryRef.current;
    return queueSendMode(mode, status === 'ready', live.stateEvent?.state ?? 'idle', provider,
      headless, message, live.events, live.askOpen ? live.askPayload : null);
  }, [chat, provider, headless]);
  // Jev salvo e indisponível vai pela fila; o aviso do painel só aparece com fila, então o envio avisa.
  const jevFallback = useCallback((message: string): DeliveryFeedback | null => {
    const { mode, status, help } = deliveryRef.current;
    if (mode !== 'jev' || status === 'ready' || status === 'loading') return null;
    const live = chat.use.getState();
    return queueSendMode('jev', true, live.stateEvent?.state ?? 'idle', provider, headless, message, live.events, null)
      ? { text: m.mobile_queue_jev_fallback({ reason: help.replace(/[\s.…]+$/, '') }), warning: true } : null;
  }, [chat, provider, headless]);
  const dictationStyle = useDictationStyleLabel(styleServer);
  // Organização desligada na máquina da sessão: todo estilo volta cru, então a barra não oferece versões.
  const organizationOff = useDictationOrganization(styleServer) === 'off';
  const [commandSheetOpen, setCommandSheetOpen] = useState(false);
  // Comandos e rodapé abrem a mesma folha; o número sobe a cada pedido.
  const [selectorRequest, setSelectorRequest] = useState<{ which: 'model' | 'effort' | 'mode' | 'account' | 'usage'; n: number } | null>(null);
  const lastSettingsRequest = useRef<number | null>(null);
  // null = pergunta lateral fechada; string = a pergunta que veio com o `/btw` (pode ser vazia).
  const [sideQuestion, setSideQuestion] = useState<string | null>(null);
  // Só é definido quando o app MOVE o cursor (ditado, undo, draft); o onSelectionChange devolve o
  // controle ao campo logo em seguida — preso, ele impediria a pessoa de mexer no cursor.
  const [selection, setSelection] = useState<{ start: number; end: number } | undefined>();
  // Seleção que o campo informou por último: decide qual palavra é o `/nome` das sugestões. null =
  // ainda não informou; vale o fim do texto.
  const [caret, setCaret] = useState<{ start: number; end: number } | null>(null);
  const selectionRef = useRef(caret);
  selectionRef.current = selection ?? caret;
  const undoTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const autoTimerRef = useRef<ReturnType<typeof setInterval> | null>(null);

  const limparUndo = useCallback(() => {
    setUndo(null);
    if (undoTimerRef.current) {
      clearTimeout(undoTimerRef.current);
      undoTimerRef.current = null;
    }
  }, []);

  const cancelarAuto = useCallback(() => {
    if (autoTimerRef.current) {
      clearInterval(autoTimerRef.current);
      autoTimerRef.current = null;
    }
    if (mountedRef.current) setAutoN(null);
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    activeRef.current = AppState.currentState === 'active';
    const sub = AppState.addEventListener('change', (next) => {
      activeRef.current = next === 'active';
      if (next !== 'active') {
        activityGenerationRef.current++;
        cancelVoiceSend();
        cancelarAuto();
      }
    });
    return () => {
      mountedRef.current = false;
      cancelVoiceSend();
      cancelarAuto();
      sub.remove();
    };
  }, [cancelarAuto, cancelVoiceSend]);

  const handleChangeText = useCallback(
    (v: string) => {
      cancelVoiceSend();
      textRef.current = v;
      persistText(v);
      setText(v);
      if (undo) limparUndo();
      if (autoN !== null) cancelarAuto();
    },
    [undo, autoN, limparUndo, cancelarAuto, persistText, cancelVoiceSend],
  );
  const handleInputChangeText = useCallback((value: string) => {
    if (!ignoreDismissChangesRef.current) handleChangeText(value);
  }, [handleChangeText]);

  // draft devolvido pelo cancelar do picker (Task 3): adota quando muda
  useEffect(() => {
    if (draft === adoptedDraftRef.current) return;
    adoptedDraftRef.current = draft;
    if (draft !== undefined && draft !== text) {
      setText(draft);
      setSelection({ start: draft.length, end: draft.length });
    }
  }, [draft]);
  // Adota por identidade (o mesmo texto devolvido duas vezes entra as duas); o ref segura a
  // remontagem dupla do StrictMode antes de o pai limpar.
  const adoptedReturnedRef = useRef<{ text: string } | undefined>(undefined);
  useEffect(() => {
    if (!returned || returned === adoptedReturnedRef.current) return;
    adoptedReturnedRef.current = returned;
    const typed = textRef.current.trim() ? textRef.current : '';
    const next = typed ? `${returned.text}\n\n${typed}` : returned.text;
    textRef.current = next;
    setText(next);
    setSelection({ start: returned.text.length, end: returned.text.length });
    onReturnedAdopted?.();
  }, [returned]);
  // Repetir um envio recusado com anexo já enviado gera o mesmo texto: o snapshot não bloqueia.
  const submissionBlocksSend = !!submission
    && (isSubmitting(serverId, name) || submission.text.trim() !== composeForSend(text, refs, pendingAttachments));
  const hasContent = text.trim().length > 0 || pendingAttachments.length > 0 || refs.length > 0;

  // A primeira mensagem já pode ter chegado antes de esta tela montar: nunca criar outro eco.
  const sendText = useCallback(async (value: string, revision?: number, explicit = false, timing: QueueSendMode | null = deliveryTiming(value) ?? null,
    notice: DeliveryFeedback | null = null): Promise<void> => {
    const pair = !!(sendToPair && pairPeers?.length);
    const mode = pair ? undefined : timing ?? undefined;
    // O aviso descreve um envio que aconteceu: os caminhos que não chamam o send não o mostram.
    const send = async () => {
      revealOnSend(serverId, name);
      await (mode ? chat.send(value, revision, mode) : chat.send(value, revision));
      if (notice && !pair) chat.showDeliveryFeedback(notice);
    };
    if (!firstInputId) return send();
    const snapshot = readFirstInput(serverId, name);
    // Tentativa já confirmada e apagada enquanto o campo ainda mostrava o texto do handoff: não reenviar.
    const handoff = adoptedDraftRef.current;
    if (!snapshot && handoff !== undefined && value.trim() === handoff.trim()) {
      adoptedDraftRef.current = undefined;
      if (persistText('')) setText('');
      return;
    }
    if (snapshot?.id !== firstInputId) {
      return send();
    }
    if (snapshot.phase === 'send_unknown') {
      if (!explicit || readDraft(serverId, name)?.submission) {
        throw new Error(useNewConversation.getState().issues[serverId]?.message ?? m.nova_conversa_envio_incerto());
      }
      if (!abandonUnknownAttempt(serverId, snapshot.id)) {
        throw new Error(useNewConversation.getState().issues[serverId]?.message ?? m.nova_conversa_envio_incerto());
      }
      return send();
    }
    if (value.trim() !== firstInputMessage(snapshot).trim()) {
      return send();
    }
    if (snapshot.phase === 'created') await sendFirstInput(serverId, snapshot.id);
    const current = readFirstInput(serverId, name);
    if (!current || current.id !== snapshot.id) return;
    if (current.phase === 'sent') {
      confirmFirstInput(snapshot.id);
      return;
    }
    const issue = useNewConversation.getState().issues[serverId];
    throw new Error(issue?.message ?? (current.phase === 'created'
      ? m.composer_falha_envio() : m.nova_conversa_envio_incerto()));
  }, [serverId, name, firstInputId, draft, chat, persistText, deliveryTiming, sendToPair, pairPeers]);

  // Só a resposta pronta sai: o rascunho e os anexos do campo ficam onde estão.
  const answerOwnerAsk = useCallback(async (reply: string): Promise<boolean> => {
    if (sendingRef.current || isSubmitting(origin.serverId, origin.name)) return false;
    sendingRef.current = true;
    setSending(true);
    try {
      await sendText(reply, undefined, true);
      setError('');
      return true;
    } catch (e) {
      setError(e instanceof Error ? e.message : m.composer_falha_envio());
      return false;
    } finally {
      sendingRef.current = false;
      setSending(false);
    }
  }, [sendText, origin]);

  const handleSend = useCallback(async (voiceReady = false) => {
    if (voiceReady && (chat.use.getState().queueEdit || submissionBlocksSend || sendingRef.current || sending || uploading
      || blockedRef.current || (!textRef.current.trim() && !pendingAttachments.length)
      || !activeRef.current || !navigation.isFocused())) {
      setError((current) => current || m.composer_voice_send_cancelled());
      return;
    }
    // Em edição o botão é o Atualizar: troca o texto da mensagem na fila, sem enviar nada.
    if (queueEdit) {
      if (!canUpdateQueueEdit(text, queueEdit.refs)) return;
      // O texto editado é o que o agente recebe quando a fila andar.
      if (!canSendTo(origin.serverId) && !(await ensureAiConsent())) return;
      await chat.submitQueueEdit(text);
      return;
    }
    if (!voiceReady && deferVoiceSendRef.current('send')) return;
    let trimmed = textRef.current.trim();
    let hasAttach = pendingAttachments.length > 0;
    let sentRefs = refsForMessage(refs, trimmed);
    if (!trimmed && !hasAttach && !sentRefs.length) return;
    if (submissionBlocksSend) return;
    if (sendingRef.current || sending || uploading) return;
    if (!canSendTo(origin.serverId)) {
      if (!(await ensureAiConsent()) || !mountedRef.current || !activeRef.current) return;
      // Com a folha aberta o campo pode ter mudado: vai o que está na tela no toque em Continuar.
      trimmed = textRef.current.trim();
      hasAttach = attachmentsRef.current.length > 0;
      sentRefs = refsForMessage(contextRefsSnapshot(refsKey), trimmed);
      if (!trimmed && !hasAttach && !sentRefs.length) return;
      if (sendingRef.current || blockedRef.current) return;
    }
    // `/btw` não é mensagem nem entra na fila: abre a pergunta lateral. Só o Claude tem o comando.
    const btw = !hasAttach && !sentRefs.length && isClaude ? sideQuestionOf(trimmed) : null;
    if (btw !== null) {
      if (!persistText('')) return;
      textRef.current = '';
      setText('');
      setSideQuestion(btw);
      return;
    }
    if (blockedRef.current || !persistText(textRef.current)) return;
    const sentRevision = draftRef.current!.revision;
    // Só o envio de texto puro viaja do campo ao destino; com anexo, citação ou para o grupo o eco nasce depois,
    // e comando não vira mensagem.
    if (!hasAttach && !sentRefs.length && !reducedMotion && !firstInputId && !trimmed.startsWith('/') && !(sendToPair && pairPeers?.length)) {
      takeoff(flightRoute(serverId, name), trimmed, inputRef.current);
    }
    sendingRef.current = true;
    versionRequestRef.current++;
    limparUndo();
    cancelarAuto();
    // Como no app do Claude: enviou, o teclado desce e a conversa aparece inteira.
    // A autocorreção do fechamento não é texto novo; só o próximo foco retoma a edição.
    ignoreDismissChangesRef.current = true;
    Keyboard.dismiss();
    setSending(true);
    setError('');
    const stop = () => {
      setSending(false);
      sendingRef.current = false;
    };
    const body = composeWithContextRefs(sentRefs, trimmed);
    let finalText = body;
    // Remover anexo fica desligado durante o envio; colar no meio dele acrescenta um que espera a próxima vez.
    const sentAttachments = attachmentsRef.current;
    if (sentAttachments.length) {
      const target = { serverId: origin.serverId, name: origin.name, transcript: transcriptRef.current };
      const inserts: string[] = [];
      setUploading(true);
      try {
        for (const attach of sentAttachments) {
          const ready = reusableUploadPath(attach, target);
          const server = useServers.getState().servers.find((s) => s.id === origin.serverId);
          // O que esta tela não subiu pode ser antigo, e o servidor apaga por idade: a cópia daqui sobe de novo.
          const gone = !!ready && !!server && !uploadsRef.current.has(attach.uri) && await uploadGone(server, origin.name, ready);
          let sent = ready && !gone ? { ...attach, uploadedPath: ready } : null;
          if (!sent) {
            if (!server) {
              setError(m.chat_servidor_removido());
              stop();
              return;
            }
            // Reaproveita o upload no ar e, se ele falhar, tenta uma vez mais; falha anterior já saiu do mapa.
            const inFlight = uploadsRef.current.get(attach.uri);
            let uploaded: UploadedFields;
            try {
              uploaded = await startUpload(attach).catch((e: unknown) => {
                if (!inFlight || isAbortError(e) || e instanceof DraftSaveError) throw e;
                return startUpload(attach);
              });
            } catch (e) {
              // Cancelado pela tela fechando ou pela sessão recriada, ou rascunho que não gravou (o aviso
              // dele já está na tela): não é falha de upload.
              if (!isAbortError(e) && !(e instanceof DraftSaveError)) {
                // O backend diz o motivo (tamanho, formato); o texto e os anexos continuam no rascunho, e
                // os que já subiram guardam o caminho para não subir de novo.
                setError(e instanceof Error && e.message ? `${m.board_falha_upload()}: ${e.message}` : m.board_falha_upload());
              }
              stop();
              return;
            }
            sent = { ...attach, ...uploaded, uploadedFor: target };
            if (!recordUpload(attach.uri, { ...uploaded, uploadedFor: target })) {
              stop();
              return;
            }
          }
          inserts.push(attachInsert(sent, sent.uploadedPath));
        }
      } finally {
        setUploading(false);
      }
      finalText = withAttach(body, inserts.join(' '));
    }
    if (!finalText.trim()) {
      stop();
      return;
    }
    // Depois do upload: o turno pode ter acabado nele, e Direto ou Jev numa sessão parada não fazem sentido.
    let timing: QueueSendMode | undefined = deliveryTiming(trimmed);
    if (sentAttachments.length && typeof timing === 'object' && timing.kind === 'jev') timing = { ...timing, task: '' };
    const fallbackNotice = timing ? null : jevFallback(trimmed);
    // Como o texto, os anexos enviados saem do campo já; só a falha os devolve, com o caminho do upload.
    const uploadedSent = attachmentsRef.current.filter((a) => sentAttachments.some((x) => x.uri === a.uri));
    const unsent = attachmentsRef.current.filter((a) => !uploadedSent.includes(a));
    const attachmentsLeft = mountedRef.current && uploadedSent.length > 0 && persistDraft({ attachments: unsent });
    if (attachmentsLeft) setPendingAttachments(unsent);
    let groupPendingId: string | null = null;
    try {
      const snapshot = firstInputId ? readFirstInput(serverId, name) : null;
      const firstDraft = !!snapshot && snapshot.id === firstInputId && firstInputMessage(snapshot).trim() === finalText.trim();
      const sendToPairNow = !firstDraft && sendToPair && !!pairPeers?.length && !finalText.trimStart().startsWith('/');
      if (sendToPairNow && pairPeers?.length) {
        const server = useServers.getState().servers.find((s) => s.id === serverId);
        if (!server) throw new Error(m.chat_servidor_removido());
        const recipients = [name, ...pairPeers];
        await submitConversationDraft(serverId, name, finalText, async () => {
          groupPendingId = `pending-group-${Date.now()}`;
          chat.use.setState((current) => ({ pending: [...current.pending, { id: groupPendingId!, text: finalText }] }));
          const results = await broadcast(recipients, finalText, server);
          const failedRecipients = recipients.filter((recipient) => !results[recipient]?.ok);
          if (failedRecipients.length) {
            const delivered = recipients.filter((recipient) => results[recipient]?.ok);
            const detail = failedRecipients.map((recipient) => formataErro(results[recipient]?.error)).find(Boolean);
            throw new Error(
              `${delivered.length ? m.chat_chegou_mas({ n: delivered.join(', ') }) : ''}${m.chat_nao_chegou_em()}${failedRecipients.join(', ')} (${detail ?? m.board_falha_envio()})`,
            );
          }
        }, sentRevision);
      } else {
        await sendText(finalText, sentRevision, true, timing ?? null, fallbackNotice);
      }
      sentOkRef.current = true;
      // Enviada por aqui: a tentativa que ficou guardada recriaria o rascunho com o que já foi.
      const first = firstInputId ? readFirstInput(serverId, name) : null;
      if (first && first.id === firstInputId && first.phase === 'created') discardAttempt(serverId, first.id);
      removeSentContextRefs(refsKey, sentRefs);
      closeDictation();
      // Só saem os enviados: colar durante o envio acrescenta um que ainda espera a vez.
      const rest = attachmentsRef.current.filter((a) => !sentAttachments.some((x) => x.uri === a.uri));
      if (sentAttachments.length && persistDraft({ attachments: rest })) {
        for (const a of sentAttachments) {
          dropUpload(a.uri);
          dropCopy(a.uri);
        }
        setPendingAttachments(rest);
        // Outra tela desta conversa aberta durante o envio ainda mostra o anexo: o aviso vem depois da limpeza.
        chat.use.setState((s) => ({ draftUpdate: s.draftUpdate + 1 }));
      }
    } catch (e) {
      if (groupPendingId) {
        chat.use.setState((current) => ({ pending: current.pending.filter((item) => item.id !== groupPendingId) }));
      }
      if (attachmentsLeft && mountedRef.current) {
        const back = mergeAttachments(uploadedSent, attachmentsRef.current);
        if (persistDraft({ attachments: back })) setPendingAttachments(back);
      }
      const msg = e instanceof Error ? e.message : m.composer_falha_envio();
      setError(msg);
    } finally {
      setSending(false);
      sendingRef.current = false;
    }
  }, [text, sending, uploading, chat, sendText, limparUndo, cancelarAuto, pendingAttachments, setPendingAttachments, serverId, name, firstInputId, pairPeers, sendToPair, persistText, persistDraft, origin, submissionBlocksSend, isClaude, closeDictation, queueEdit, navigation, refs, refsKey, deliveryTiming, jevFallback, startUpload, recordUpload, reducedMotion]);

  // O "Enviar respostas" das letras usa este mesmo Enviar, com o que estiver no campo. Em edição da fila o botão
  // do campo é o Atualizar: aí as letras ficam sem o Enviar.
  const handleSendRef = useRef(handleSend);
  useEffect(() => { handleSendRef.current = handleSend; }, [handleSend]);
  const sendForAnswers = useCallback(async () => {
    sentOkRef.current = false;
    await handleSendRef.current();
    return sentOkRef.current;
  }, []);
  useEffect(() => {
    const route = `${serverId}::${name}`;
    const mine = useComposerSend.getState()[route]?.send === sendForAnswers;
    if (queueEdit) {
      if (mine) useComposerSend.setState((s) => { const { [route]: _gone, ...rest } = s; return rest; }, true);
      return;
    }
    useComposerSend.setState({ [route]: { text, send: sendForAnswers } });
  }, [serverId, name, text, queueEdit, sendForAnswers]);
  useEffect(() => () => {
    const route = `${serverId}::${name}`;
    if (useComposerSend.getState()[route]?.send !== sendForAnswers) return;
    useComposerSend.setState((s) => { const { [route]: _gone, ...rest } = s; return rest; }, true);
  }, [serverId, name, sendForAnswers]);

  // auto-envio: contagem de 3s
  const iniciarAuto = useCallback(
    (textoParaEnviar: string) => {
      cancelarAuto();
      const generation = activityGenerationRef.current;
      const revision = draftRef.current?.revision;
      const deadline = Date.now() + 3000;
      setAutoN(3);
      autoTimerRef.current = setInterval(() => {
        if (!mountedRef.current || !activeRef.current || generation !== activityGenerationRef.current
          || textRef.current !== textoParaEnviar || draftRef.current?.revision !== revision) {
          cancelarAuto();
          return;
        }
        const rest = deadline - Date.now();
        if (rest <= 0) {
          cancelarAuto();
          const typed = textoParaEnviar.trim();
          // Mesmo caminho do botão Enviar: as citações da bandeja vão na frente e saem dela só se
          // o envio der certo. Comando de barra não leva citação.
          const sentRefs = refsForMessage(contextRefsSnapshot(refsKey), typed);
          const toSend = composeWithContextRefs(sentRefs, typed);
          if (!toSend || sendingRef.current) return;
          sendingRef.current = true;
          versionRequestRef.current++;
          limparUndo();
          setSending(true);
          void sendText(toSend, revision)
            .then(() => { removeSentContextRefs(refsKey, sentRefs); setError(''); closeDictation(); })
            .catch((e: unknown) => {
              const msg = e instanceof Error ? e.message : m.composer_falha_envio();
              setError(msg);
            })
            .finally(() => { sendingRef.current = false; setSending(false); });
          return;
        }
        setAutoN(Math.ceil(rest / 1000));
      }, 250);
    },
    [cancelarAuto, sendText, limparUndo, closeDictation, refsKey],
  );

  const offerUndo = useCallback((before: string, raw: string, cleaned: string, revision: number) => {
    limparUndo();
    if (!raw.trim() || raw.trim() === cleaned.trim()) return;
    setUndo({ before, raw: raw.trim(), revision });
    undoTimerRef.current = setTimeout(limparUndo, 10_000);
  }, [limparUndo]);

  // Texto e trechos que o rascunho já guardou vão ao campo.
  const showDraft = useCallback((value: ConversationDraft | null) => {
    const next = value?.text ?? '';
    draftRef.current = value;
    syncDictated(value);
    setHeard(null);
    textRef.current = next;
    setText(next);
    setSelection({ start: next.length, end: next.length });
  }, [syncDictated]);

  // Outra tela da mesma conversa relê o rascunho quando a lista de falas muda.
  const refreshOthers = useCallback(() => chat.use.setState((current) => ({ draftUpdate: current.draftUpdate + 1 })), [chat]);
  const attachVoice = useCallback((item: PendingAttach): boolean => {
    const others = attachmentsRef.current.filter((a) => a.voiceId !== item.voiceId);
    // O id começa pela hora da gravação: a mais antiga vem primeiro.
    const next = [...others.filter((a) => !a.voiceId), ...[...others.filter((a) => a.voiceId), item].sort((a, b) => (a.voiceId! < b.voiceId! ? -1 : 1))];
    if (!persistDraft({ attachments: next })) return false;
    setPendingAttachments(next);
    refreshOthers();
    return true;
  }, [persistDraft, setPendingAttachments, refreshOthers]);

  // A fala que não virou texto passa a anexo da mensagem: o Enviar funciona e o microfone fica livre. Também a de antes de um
  // /clear, que sobe de novo para esta conversa. Sem fala, ela só espera na linha.
  const attachFailedDictation = useCallback((): boolean => {
    if (!mountedRef.current || blockedRef.current) return false;
    try {
      const voice = readDictation(origin.serverId, origin.name);
      const audio = voice?.status === 'failed' && !voice.text ? dictationVoice(voice) : null;
      if (!voice || !audio) return false;
      const owner = { transcript: voice.transcript, life: voice.life };
      // Sem a vida não dá para separar outra sessão de um /clear, e a fala fica com esta.
      if (owner.life && lifeRef.current && fromAnotherSession(owner, transcriptRef.current, lifeRef.current)) {
        setRecoverable(setVoiceAside(origin.serverId, origin.name, audio, owner));
      } else if (voice.silent) {
        if (!parkVoice(audio, origin.serverId, origin.name, voiceOwner(), true)) return false;
      } else if (!attachVoice({ ...audio, ...(voice.serverPath ? { uploadedPath: voice.serverPath,
        uploadedFor: { serverId: origin.serverId, name: origin.name, transcript: voice.transcript } } : {}) })) return false;
      // Falhando a limpeza, a próxima leitura refaz a troca pelo mesmo id.
      clearDictation(origin.serverId, origin.name);
      setDictation(null);
      return true;
    } catch (e) {
      setDraftIssue(e instanceof Error ? e.message : m.draft_read_error());
      return false;
    }
  }, [origin, attachVoice, voiceOwner]);
  useEffect(() => {
    if (dictation?.status !== 'failed' || transcribing) return;
    // Sem saber ainda quem é esta conversa, a fala identificada espera: ela pode ser de outra sessão.
    if ((dictation.transcript || dictation.life) && transcript === null && life === null) return;
    attachFailedDictation();
  }, [dictation, transcribing, transcript, life, attachFailedDictation]);
  // O que voltou pelo Desfazer, ou que a gravação interrompida deixou, entra na mensagem.
  useEffect(() => {
    if (readBlocked) return;
    for (const item of waiting) {
      // Outra tela desta conversa pode tê-lo levado neste mesmo aviso.
      if (!usePendingDictations.getState().items.includes(item)) continue;
      const owner = { transcript: item.transcript ?? null, life: item.life };
      // Sem saber ainda quem é esta conversa, o áudio identificado espera na linha.
      if ((owner.transcript || owner.life) && transcript === null && life === null) continue;
      if (fromAnotherSession(owner, transcript, life)) {
        // Só entra na mensagem se a pessoa o recuperar.
        try {
          setRecoverable(setVoiceAside(origin.serverId, origin.name, dictationAttachment(item), owner));
          forgetDictations([item.id]);
        } catch (e) { setDraftIssue(e instanceof Error ? e.message : m.draft_write_error()); }
        continue;
      }
      if (!item.silent && attachVoice(dictationAttachment(item))) forgetDictations([item.id]);
    }
  }, [waiting, readBlocked, attachVoice, transcript, life, origin]);

  const runTranscription = useCallback(async (voice: DictationDraft, source: DictationSource, server: Server, generation: number, allowAuto: boolean,
    stop?: RecordingStop) => {
    if (transcribingRef.current) return;
    const intent = voiceSendRef.current;
    if (intent && !intent.dictationId) intent.dictationId = voice.id;
    transcribingRef.current = true;
    versionRequestRef.current++;
    if (mountedRef.current) {
      setTranscribing(true);
      setError((current) => voiceSendRef.current?.cancelled ? current : '');
    }
    try {
      writeDictation(origin.serverId, origin.name, voice);
      forgetDictations([voice.id]);
    } catch (e) {
      if ('file' in source) source.pieces?.abort();
      releaseDictation(voice.id);
      cancelVoiceSend();
      if (mountedRef.current) {
        setError(e instanceof Error ? e.message : m.draft_write_error());
        setTranscribing(false);
      }
      transcribingRef.current = false;
      return;
    }
    if (mountedRef.current) setDictation(voice);
    let wanted = true;
    const cut = new Promise<null>((resolve) => { jobRef.current = { id: voice.id, cut: () => { wanted = false; resolve(null); } }; });
    try {
      const outcome = await Promise.race([cut, runDictation(server, origin.serverId, origin.name, voice, source, {
        stoppedAt: stop?.stoppedAt, fileAt: stop?.fileAt,
        onRepeat: () => { if (wanted && mountedRef.current) setRepeating(true); },
        check: () => {
          const sessions = useSessions.getState();
          const live = sessions.byServerRecord?.[origin.serverId]?.find((s) => s.name === origin.name)
            ?? sessions.rows.find((s) => s.serverId === origin.serverId && s.name === origin.name);
          const currentTranscript = live ? live.jsonl || null : transcriptRef.current;
          // Pelo caminho guardado o servidor acha o áudio mesmo depois de um /clear; o resultado fica `ready`.
          if ('file' in source && voice.transcript !== null && currentTranscript !== voice.transcript) {
            throw new Error(m.composer_ditado_anterior());
          }
          // Só o app em segundo plano adia o POST (o sistema pode matá-lo); trocar de conversa não.
          if (AppState.currentState !== 'active' || generation !== activityGenerationRef.current) {
            throw new Error(m.composer_ditado_interrompido());
          }
        },
        isActive: () => wanted && mountedRef.current && activeRef.current && !blockedRef.current && navigation.isFocused()
          && generation === activityGenerationRef.current
          // Com o guardado, não com o de antes da fala: o ditado anterior pode ter sido organizado durante esta.
          // Sem rascunho nesta tela, o guardado é da sessão anterior de mesmo nome.
          && textRef.current.trim() === draftRef.current?.text.trim()
          && (voice.transcript === null || voice.transcript === transcriptRef.current),
      })]);
      if (!outcome) return;
      const { completed, text: trimmed, raw, aviso, organized, saved } = outcome;
      if (aviso || !completed.draft) cancelVoiceSend(!aviso);
      const startAuto = (field: ConversationDraft, spoken: string, warning: string) => {
        if (allowAuto && !voiceSendRef.current && podeEnviarSozinho({
          motivo: voice.motivo, texto: spoken, aviso: warning || null,
          rascunhoAntes: !!voice.before.trim() || field.attachments.length > 0 || !!field.submission,
        })) iniciarAuto(field.text);
      };
      if (mountedRef.current) {
        setDictation(completed.dictation);
        if (completed.draft) {
          // Relido: a organização que falha na hora já mexeu nele.
          showDraft(readDraft(origin.serverId, origin.name) ?? completed.draft);
          offerUndo(voice.before, raw, trimmed, completed.draft.revision);
          setLimitStop(voice.motivo === 'teto' ? voice.durationMs ?? null : null);
          if (aviso) setError(aviso);
          if (!organized) startAuto(completed.draft, trimmed, aviso);
        }
      }
      void organized?.then(({ text: spoken, notice, draft: field }) => {
        if (!mountedRef.current) { if (notice) toast.aviso(notice); return; }
        // Outra sessão no mesmo nome (/clear): o ditado ficou com a anterior.
        if (field && draftOfAnotherSession(field, transcriptRef.current, lifeRef.current)) return;
        if (notice) addError(notice);
        // Na mesma revisão do cru, ninguém mexeu no campo nem começou outro ditado.
        if (field && field.revision === completed.draft?.revision && generation === activityGenerationRef.current && navigation.isFocused()) {
          startAuto(field, spoken, aviso || notice);
        }
      });
      // Ditado em pedaços: a subida do arquivo termina depois do texto, e é ela (runDictation) que decide a cópia local.
      if (saved) {
        saved.catch((e: unknown) => {
          const msg = e instanceof Error ? e.message : m.composer_falha_transcricao();
          if (!mountedRef.current) { toast.erro(msg); return; }
          addError(msg);
        });
      } else if (completed.draft && !completed.dictation && voice.audio) dropCopy(voice.audio.uri);
    } catch (e) {
      const issue = e instanceof Error ? e.message : m.composer_falha_transcricao();
      // A gravação nova já mandou o código na medida dela.
      if (!stop) reportPending(`retry_${failureCode(issue)}`, 'erro');
      cancelVoiceSend(false);
      // Na linha do áudio ela já diz o que acontece: não há erro a mostrar.
      if (mountedRef.current && !attachFailedDictation()) {
        if (e instanceof DictationError && e.storageIssue) setDraftIssue(e.storageIssue);
        try {
          setDictation(readDictation(origin.serverId, origin.name));
        } catch (readError) {
          setDraftIssue(readError instanceof Error ? readError.message : m.draft_read_error());
        }
        setError(issue);
      }
    } finally {
      transcribingRef.current = false;
      if (mountedRef.current) { setTranscribing(false); setRepeating(false); }
    }
  }, [origin, offerUndo, iniciarAuto, navigation, showDraft, cancelVoiceSend, addError, attachFailedDictation]);

  const handleTranscribe = useCallback(
    async (file: File, motivo: MotivoFim, uri: string, stop?: RecordingStop, pieces?: PiecesHandle | null, allowAuto = true) => {
      const target = recordingTargetRef.current;
      if (!target) { pieces?.abort(); endRecording(uri); return; }
      const generation = activityGenerationRef.current;
      // Com outra transcrição no ar, esta fala só fica guardada. Livre, bloqueia outro início enquanto a cópia é feita.
      const free = !transcribingRef.current;
      if (free) {
        transcribingRef.current = true;
        if (mountedRef.current) setTranscribing(true);
      } else pieces?.abort();
      const { id, uri: kept } = await keepDictation({ screen, serverId: origin.serverId, estilo: target.estilo, uri, file, name: file.name, mime: file.type,
        durationMs: stop?.durationMs, ...targetOwner(target) }, free);
      if (!free) return;
      transcribingRef.current = false;
      const voice: DictationDraft = {
        version: 1, id, audio: { uri: kept, name: file.name, mime: file.type, kind: 'file' },
        transcript: target.snapshot.transcript, draftRevision: target.snapshot.revision,
        before: target.snapshot.text.trim(), motivo, estilo: target.estilo, durationMs: stop?.durationMs,
        status: 'pending', text: '', raw: '', issue: '', ...(target.snapshot.life ? { life: target.snapshot.life } : {}),
      };
      await runTranscription(voice, { file, pieces }, target.server, generation, allowAuto && generation === target.generation, stop);
    },
    [runTranscription, origin, screen],
  );

  const handsFree = useHandsFree((s) => s.on);
  const { gravando, rms, iniciar, parar, limit } = useDitado({
    server: styleServer,
    pieces: true,
    handsFree,
    onFim: handleTranscribe,
    onStart: (audio) => beginRecording({ screen, serverId: origin.serverId, estilo: recordingTargetRef.current?.estilo, ...audio,
      ...(recordingTargetRef.current ? targetOwner(recordingTargetRef.current) : {}) }),
    onLeftover: (audio) => {
      const target = recordingTargetRef.current;
      if (target) void keepDictation({ screen, serverId: origin.serverId, estilo: target.estilo, ...audio, ...targetOwner(target), file: null }, false);
      else endRecording(audio.uri);
    },
    onErroParada: (e) => {
      cancelVoiceSend();
      if (mountedRef.current) setError(e.message === 'ditado_parada_falhou' ? m.composer_falha_gravacao() : e.message || m.composer_falha_gravacao());
    },
  });
  const recordingRef = useRef(gravando);
  recordingRef.current = gravando;
  stopRecordingRef.current = () => { if (gravando) void parar('escondeu'); };

  const handleCancelRecording = useCallback(() => {
    // A parada pedida por Enviar ainda deve guardar o áudio.
    if (!voiceSendRef.current) recordingTargetRef.current = null;
    cancelVoiceSend();
    void parar('botao');
  }, [cancelVoiceSend, parar]);

  const handleMicPress = useCallback(async () => {
    if (transcribingRef.current || micStartingRef.current) return;
    if (gravando) {
      void parar('botao');
      return;
    }
    if (dictation || !mountedRef.current || !activeRef.current) return;
    // Depois da folha, a tela pode ter saído.
    if (!hasAiConsent() && (!(await ensureAiConsent()) || !mountedRef.current || !activeRef.current)) return;
    // Outra montagem pode ter começado a transcrever depois do último render desta.
    try {
      if (readDictation(origin.serverId, origin.name)?.status === 'pending') {
        setError(m.composer_aguarde_transcricao());
        return;
      }
    } catch (e) {
      setDraftIssue(e instanceof Error ? e.message : m.draft_read_error());
      return;
    }
    if (autoN !== null) cancelarAuto();
    micStartingRef.current = true;
    setMicStarting(true);
    try {
      const server = useServers.getState().servers.find((s) => s.id === origin.serverId);
      if (!server) throw new Error(m.chat_servidor_removido());
      if (blockedRef.current || !persistText(textRef.current)) return;
      const snapshot = draftRef.current!;
      // Mesmo vazio precisa de revisão em disco para comparar o retorno da voz.
      writeDraft(origin.serverId, origin.name, snapshot);
      const style = dictationStyleStore(server).getState();
      recordingTargetRef.current = { server: { ...server }, snapshot,
        generation: activityGenerationRef.current, estilo: style.pronto ? style.valor : undefined };
      // O Enviar que esperava o organizado do ditado anterior não vale para este.
      cancelVoiceSend();
      voiceSendRef.current = null;
      versionRequestRef.current++;
      closeDictation();
      await iniciar();
      // O diálogo de permissão pode resolver antes de chegar o AppState active.
      if (mountedRef.current && recordingTargetRef.current) {
        recordingTargetRef.current.generation = activityGenerationRef.current;
      }
    } catch (e) {
      const msg = e instanceof Error ? e.message : '';
      if (msg === 'permission_denied') {
        setError(m.composer_sem_acesso_mic());
      } else {
        setError(e instanceof Error ? e.message : m.composer_falha_gravacao());
      }
    } finally {
      micStartingRef.current = false;
      if (mountedRef.current) setMicStarting(false);
    }
  }, [gravando, iniciar, parar, autoN, cancelarAuto, dictation, origin, persistText, closeDictation, cancelVoiceSend]);

  const handleUndo = useCallback(() => {
    if (!undo) return;
    cancelarAuto();
    if (draftRef.current?.revision !== undo.revision) { limparUndo(); return; }
    const { before, raw } = undo;
    const restored = before ? `${before} ${raw}` : raw;
    if (!persistText(restored)) return;
    textRef.current = restored;
    setText(restored);
    limparUndo();
    setSelection({ start: restored.length, end: restored.length });
  }, [undo, limparUndo, cancelarAuto, persistText]);

  // O ditado como está no campo, se ninguém mexeu no trecho dele.
  const untouchedDictation = useCallback((id: string) => {
    const current = draftRef.current;
    const intact = current?.text === textRef.current ? intactDictation(current, id) : null;
    return intact && { draft: current!, ...intact };
  }, []);

  // Como no PC: o cru já está aqui; os estilos saem do /ditado/relimpar e ficam guardados no rascunho.
  // Só o trecho do ditado muda. Editado, ele recusa a troca, para não perder o que foi digitado.
  const handleVersion = useCallback(async (id: string, version: string) => {
    if (revising !== null) return;
    // A contagem levaria o texto da versão anterior.
    cancelarAuto();
    const asked = untouchedDictation(id);
    if (!asked) { setError(m.native_dictation_draft_changed()); return; }
    let next = asked.info.versions[version];
    let applied = version;
    const request = ++versionRequestRef.current;
    if (next === undefined) {
      if (!hasAiConsent() && !(await ensureAiConsent())) return;
      const server = useServers.getState().servers.find((s) => s.id === origin.serverId);
      if (!server) { setError(m.chat_servidor_removido()); return; }
      setRevising(version);
      setError('');
      try {
        const r = await relimparDitado(asked.info.raw, version, { ...server }, { session: origin.name });
        // Aplicada agora, ela mudaria a revisão que o ditado ou o envio seguinte espera encontrar.
        if (request !== versionRequestRef.current) return;
        next = r.text.trim();
        if (!next) { setError(m.composer_transcricao_vazia()); return; }
        // A limpeza pode desistir e devolver o cru: marca o que o servidor aplicou, não o botão.
        applied = r.estilo_aplicado && VERSION_KEYS.includes(r.estilo_aplicado) ? r.estilo_aplicado : version;
        if (r.aviso) setError(r.aviso);
      } catch (e) {
        if (mountedRef.current && request === versionRequestRef.current) setError(organizationIssue(e));
        return;
      } finally {
        if (mountedRef.current) setRevising(null);
      }
    }
    if (!mountedRef.current) return;
    // De novo: a limpeza leva segundos, e o campo continua aberto nela.
    const current = untouchedDictation(id);
    if (!current) { setError(m.native_dictation_draft_changed()); return; }
    const field = withDictationVersion(current.draft, id, applied, next);
    if (!persistDraft({ text: field.text, segments: segmentsOf(field), dictations: field.dictations })) return;
    textRef.current = field.text;
    setText(field.text);
    const end = current.segment.start + next.length;
    setSelection({ start: end, end });
    limparUndo();
  }, [revising, origin, persistDraft, untouchedDictation, limparUndo, cancelarAuto]);

  const handleRetry = useCallback(async () => {
    if (transcribingRef.current) return;
    if (!hasAiConsent() && !(await ensureAiConsent())) return;
    cancelVoiceSend();
    if (!dictation || dictation.status !== 'failed') return;
    cancelarAuto();
    const generation = activityGenerationRef.current;
    transcribingRef.current = true;
    setTranscribing(true);
    try {
      const server = useServers.getState().servers.find((s) => s.id === origin.serverId);
      if (!server) throw new Error(m.chat_servidor_removido());
      // Nome solto enquanto a pasta da conversa é a mesma (convidado só pode esse); o caminho absoluto só depois de um /clear, e aí
      // o `isActive` dá falso pelo jsonl e o resultado volta `ready`, com "Recuperar".
      const { audio, serverPath } = dictation;
      const source: DictationSource | null = audio ? { file: await dictationFile({ ...audio, id: dictation.id }) }
        : serverPath ? { arquivo: dictation.transcript === transcriptRef.current ? uploadName(serverPath) : serverPath } : null;
      if (!source) return;
      transcribingRef.current = false;
      // Repetir é explícito, mas nunca rearma o autoenvio cancelado.
      await runTranscription({ ...dictation, id: newDictationId(dictation.id), ...(audio ? { transcript: transcriptRef.current } : {}),
        status: 'pending', issue: '' }, source, { ...server }, generation, false);
    } catch (e) {
      if (mountedRef.current) setError(e instanceof Error ? e.message : m.composer_falha_transcricao());
    } finally {
      transcribingRef.current = false;
      if (mountedRef.current) setTranscribing(false);
    }
  }, [dictation, origin, runTranscription, cancelarAuto, cancelVoiceSend]);

  // Transcrever de novo as falas que iriam como áudio, da mais antiga à mais nova; a que falha volta à linha.
  const handleRetryVoices = useCallback(async () => {
    if (transcribingRef.current || dictation) return;
    if (!hasAiConsent() && !(await ensureAiConsent())) return;
    cancelVoiceSend();
    cancelarAuto();
    const generation = activityGenerationRef.current;
    try {
      const attached = (id: string) => attachmentsRef.current.find((a) => a.voiceId === id);
      const held = (id: string) => waitingDictations(usePendingDictations.getState(), screen).find((x) => x.id === id);
      for (const id of [...attachmentsRef.current.flatMap((a) => a.voiceId ?? []), ...waiting.map((x) => x.id)].sort()) {
        const parkedItem = held(id);
        const item = attached(id) ?? (parkedItem && dictationAttachment(parkedItem));
        if (!item) continue;
        const server = useServers.getState().servers.find((s) => s.id === origin.serverId);
        if (!server) throw new Error(m.chat_servidor_removido());
        const path = reusableUploadPath(item, { serverId: origin.serverId, name: origin.name, transcript: transcriptRef.current });
        // A cópia daqui primeiro: a do servidor sai por idade.
        const source: DictationSource = await dictationFile({ ...item, id }).then((file) => ({ file }), (e: unknown) => {
          if (!item.uploadedPath) throw e;
          return { arquivo: path ? uploadName(path) : item.uploadedPath };
        });
        // Enquanto o arquivo era lido, a fala pode ter sido apagada ou enviada, ou outro ditado começou.
        if (!mountedRef.current || transcribingRef.current || sendingRef.current || micStartingRef.current || recordingRef.current
          || !(attached(id) ?? held(id)) || readDictation(origin.serverId, origin.name)) return;
        if (textRef.current !== (draftRef.current?.text ?? '') && !persistText(textRef.current)) return;
        const style = dictationStyleStore(server).getState();
        const voice: DictationDraft = { version: 1, id: newDictationId(id), audio: withoutUpload(item),
          ...('arquivo' in source ? { serverPath: item.uploadedPath } : {}), ...(parkedItem?.silent ? { silent: true } : {}),
          ...(parkedItem && !transcriptRef.current && !lifeRef.current ? { transcript: parkedItem.transcript ?? null, life: parkedItem.life } : voiceOwner()), draftRevision: draftRef.current?.revision ?? 0, before: textRef.current.trim(), motivo: 'botao',
          estilo: style.pronto ? style.valor : undefined, durationMs: item.durationMs, status: 'pending', text: '', raw: '', issue: '' };
        // O ditado é gravado antes de o áudio sair de onde estava: fechado no meio, o app volta com ele.
        writeDictation(origin.serverId, origin.name, voice);
        if (attached(id)) {
          const rest = attachmentsRef.current.filter((a) => a.voiceId !== id);
          if (!persistDraft({ attachments: rest })) { clearDictation(origin.serverId, origin.name); return; }
          setPendingAttachments(rest);
          dropUpload(item.uri);
        } else forgetDictations([id]);
        // Vazio, o rascunho saiu do disco, e o retorno da voz compara a revisão dele.
        writeDraft(origin.serverId, origin.name, draftRef.current ?? { version: 1, text: '', revision: 0, transcript: transcriptRef.current, attachments: [], submission: null });
        setRepeating(true);
        await runTranscription(voice, source, { ...server }, generation, false);
      }
    } catch (e) {
      if (mountedRef.current) setError(e instanceof Error ? e.message : m.composer_falha_transcricao());
    } finally {
      if (mountedRef.current) setRepeating(false);
    }
  }, [dictation, origin, screen, waiting, cancelVoiceSend, cancelarAuto, persistText, persistDraft, setPendingAttachments, dropUpload, runTranscription]);

  const handleRemoveVoice = useCallback((id: string) => {
    if (sendingRef.current || blockedRef.current) return;
    const attached = attachmentsRef.current.find((a) => a.voiceId === id);
    try {
      if (attached) {
        const rest = attachmentsRef.current.filter((a) => a !== attached);
        if (!parkVoice(attached, origin.serverId, origin.name, voiceOwner())) { setDraftIssue(m.draft_write_error()); return; }
        if (!persistDraft({ attachments: rest })) { forgetDictations([id]); return; }
        dropUpload(attached.uri);
        setPendingAttachments(rest);
      } else if (!waitingDictations(usePendingDictations.getState(), screen).some((x) => x.id === id)) {
        // No meio da repetição: sem o ditado guardado, o texto que chegar não entra, e o microfone fica livre na hora.
        const voice = readDictation(origin.serverId, origin.name);
        const audio = voice?.id === id ? dictationVoice(voice) : null;
        if (!audio) return;
        if (!parkVoice(audio, origin.serverId, origin.name, voiceOwner(), voice?.silent)) { setDraftIssue(m.draft_write_error()); return; }
        clearDictation(origin.serverId, origin.name);
        setDictation(null);
        if (jobRef.current?.id === id) jobRef.current.cut();
      }
    } catch (e) {
      // Continua de onde saiu: os dois lugares juntos dobrariam a fala.
      forgetDictations([id]);
      setDraftIssue(e instanceof Error ? e.message : m.draft_clear_error());
      return;
    }
    discardDictation(id);
    cancelVoiceSend(false);
    setError('');
    refreshOthers();
  }, [origin, screen, persistDraft, setPendingAttachments, dropUpload, refreshOthers, cancelVoiceSend, voiceOwner]);

  // Recuperar e a inserção automática levam o texto ao campo do mesmo jeito.
  const adoptDictation = useCallback((voice: DictationDraft, before: string,
    result: { draft: ConversationDraft | null; dictation: DictationDraft | null }) => {
    setDictation(result.dictation);
    if (!result.draft) return;
    showDraft(result.draft);
    offerUndo(before, voice.raw, voice.text, result.draft.revision);
    setRemoved(null);
    setLimitStop(voice.motivo === 'teto' ? voice.durationMs ?? null : null);
    // Com a subida em curso, quem solta a cópia é ela (runDictation).
    if (!result.dictation && voice.audio && !dictationAudioSaving(voice.id)) dropCopy(voice.audio.uri);
    setError((current) => voice.issue || (voiceSendRef.current?.cancelled ? current : ''));
  }, [offerUndo, showDraft]);

  const handleRecoverDictation = useCallback(() => {
    if (!dictation?.text || dictation.status !== 'ready' || transcribingRef.current) return;
    cancelarAuto();
    const before = textRef.current.trim();
    if (!persistText(textRef.current)) return;
    try {
      adoptDictation(dictation, before, recoverDictation(origin.serverId, origin.name, dictation.id));
    } catch (e) { setDraftIssue(e instanceof Error ? e.message : m.draft_clear_error()); }
  }, [dictation, cancelarAuto, persistText, adoptDictation, origin]);

  const handleDiscardDictation = useCallback(() => {
    if (!dictation || transcribingRef.current) return;
    const audio = dictation.status === 'applied' ? null : dictationVoice(dictation);
    if (audio && !parkVoice(audio, origin.serverId, origin.name, voiceOwner(), dictation.silent)) { setDraftIssue(m.draft_write_error()); return; }
    // O ditado sai antes do áudio no rascunho: falhar no meio deixa o chip, que se tira à parte.
    try { clearDictation(origin.serverId, origin.name); } catch (e) {
      if (audio) forgetDictations([dictation.id]);
      setDraftIssue(e instanceof Error ? e.message : m.draft_clear_error());
      return;
    }
    if (audio) discardDictation(dictation.id);
    else if (dictation.audio) dropCopy(dictation.audio.uri);
    setDictation(null);
    setError('');
    if (dictation.status !== 'applied') return;
    try {
      const latest = removeDraftRecording(origin.serverId, origin.name, dictation.id);
      draftRef.current = latest;
      syncDictated(latest);
    } catch (e) { setDraftIssue(e instanceof Error ? e.message : m.draft_write_error()); }
  }, [dictation, origin, syncDictated, voiceOwner]);

  // Ditado que voltou fora da tela só entra no rascunho intacto com a conversa ativa e em foco.
  // `transcribing` nas dependências: o aviso do fim do POST chega antes de esta tela soltar a trava.
  useEffect(() => {
    if (!mountedRef.current || !activeRef.current || !navigation.isFocused() || blockedRef.current || transcribingRef.current) return;
    if (textRef.current !== (draftRef.current?.text ?? '')) return;
    try {
      const before = textRef.current.trim();
      const applied = applyReadyDictation(origin.serverId, origin.name, transcriptRef.current, lifeRef.current);
      if (applied) {
        if (applied.voice.issue) cancelVoiceSend(false);
        adoptDictation(applied.voice, before, applied);
      }
    } catch (e) {
      setDraftIssue(e instanceof Error ? e.message : m.draft_clear_error());
    }
  }, [draftUpdate, transcript, transcribing, origin, adoptDictation, cancelVoiceSend, navigation]);

  const handleSteer = useCallback(async () => {
    if (steeringRef.current) return;
    steeringRef.current = true;
    setSteering(true);
    setError('');
    const gen = chat.generation();
    try {
      const server = useServers.getState().servers.find((s) => s.id === serverId);
      if (!server) { setError(m.chat_servidor_removido()); return; }
      chat.applySteer(await steerSession(name, undefined, server), gen);
    } catch (e) {
      if (chat.generation() !== gen) return;
      const status = (e as { status?: number } | null)?.status;
      setError(status === 409 ? m.composer_fila_erro() : e instanceof Error ? e.message : m.composer_fila_erro());
    } finally {
      steeringRef.current = false;
      setSteering(false);
    }
  }, [serverId, name, chat]);

  const isKimi = provider === 'kimi';
  // Só o Kimi promove a fila inteira por ctrl-s; orientar texto do campo é outra ação.
  const showSteer = isKimi && state === 'working' && (filaCount > 0 || steering);

  const originServer = useServers((s) => s.servers.find((x) => x.id === origin.serverId));
  const dictationPlayer = dictation ? dictationAudio(originServer, origin.name, dictation.audio, dictation.serverPath) : null;
  const files = pendingAttachments.filter((a) => !a.voiceId);
  // A linha do áudio: as falas que vão com a mensagem e a que está sendo transcrita outra vez.
  const voices = [
    ...pendingAttachments.flatMap((a) => (a.voiceId ? [{ id: a.voiceId, uri: a.uri, durationMs: a.durationMs }] : [])),
    ...waiting.filter((x) => !pendingAttachments.some((a) => a.voiceId === x.id)),
    ...(repeating && dictation?.audio ? [{ id: dictation.id, uri: dictation.audio.uri, durationMs: dictation.durationMs }] : []),
  ];
  const silentVoices = voices.length > 0 && voices.every(({ id }) => waiting.some((x) => x.id === id && x.silent));
  const segments = segmentsOf(dictated && dictated.text === text ? dictated : null);
  // O áudio do ditado ainda guardado já aparece no aviso dele.
  const heldPath = dictationPlayer ? dictation?.serverPath : undefined;
  const audios = useMemo(() => (dictated?.recordings ?? []).flatMap((recording) => {
    if (recording.serverPath === heldPath) return [];
    const player = dictationAudio(originServer, origin.name, null, recording.serverPath);
    return player ? [{ id: recording.id, uri: player.uri, headers: player.headers, number: dictationNumber(dictated!, recording.id),
      durationMs: dictated!.dictations?.find((d) => d.id === recording.id)?.durationMs }] : [];
  }).sort((a, b) => a.number - b.number), [dictated, heldPath, originServer, origin]);
  const numberShown = (id: string) => (audios.length > 1 ? audios.find((a) => a.id === id)?.number ?? null : null);
  // O menu troca a versão do último ditado ouvido; sem nenhum ouvido, a do último do campo.
  const versionTarget = segments.find((s) => s.id === heard) ?? segments[segments.length - 1];
  const versionInfo = versionTarget && dictated?.dictations?.find((d) => d.id === versionTarget.id);
  const switchable = versionInfo?.raw && !organizationOff && !editing ? versionInfo : null;
  const versions = useMemo(versionOptions, []);
  const removingSegment = segments.find((s) => s.id === removing);
  const dictationMessage = dictation ? dictation.status === 'applied' ? m.composer_ditado_aplicado()
    : dictation.text ? m.composer_ditado_recuperavel({ text: dictation.text.slice(0, 80) })
    : dictation.issue || m.composer_ditado_interrompido() : '';
  const handleRemoveDictation = useCallback((id: string, withText: boolean, number: number | null) => {
    if (sendingRef.current || blockedRef.current) return;
    cancelVoiceSend();
    cancelarAuto();
    if (textRef.current !== (draftRef.current?.text ?? '') && !persistText(textRef.current)) return;
    const before = draftRef.current;
    if (!before) return;
    try {
      const latest = removeDraftRecording(origin.serverId, origin.name, id, withText);
      if (withText) showDraft(latest);
      else {
        draftRef.current = latest;
        syncDictated(latest);
      }
      limparUndo();
      closeDictation();
      setRemoved({ before, text: latest?.text ?? '', number, withText });
      chat.use.setState((s) => ({ draftUpdate: s.draftUpdate + 1 }));
    } catch (e) { setDraftIssue(e instanceof Error ? e.message : m.draft_write_error()); }
  }, [origin, chat, persistText, cancelVoiceSend, cancelarAuto, showDraft, syncDictated, limparUndo, closeDictation]);

  const handleUndoRemove = useCallback(() => {
    if (!removed || textRef.current !== removed.text || sendingRef.current || blockedRef.current) return;
    try {
      showDraft(restoreDraftRecording(origin.serverId, origin.name, removed.before));
      setRemoved(null);
      chat.use.setState((s) => ({ draftUpdate: s.draftUpdate + 1 }));
    } catch (e) { setDraftIssue(e instanceof Error ? e.message : m.draft_write_error()); }
  }, [removed, origin, chat, showDraft]);

  // O trecho do áudio que toca, ou o que sai (riscado) e o que fica (digitado) ao tirar um.
  const marks = useMemo<FieldMark[] | null>(() => {
    if (editing) return null;
    const { status, accent } = theme.tokens;
    if (removingSegment) {
      const gone = { backgroundColor: withAlpha(status.error, 0.2), color: status.error, textDecorationLine: 'line-through' as const };
      const stays = { backgroundColor: withAlpha(status.success, 0.2), color: status.success };
      return dictationParts(text, removingSegment).map((part) => ({ text: part.text,
        style: part.kind === 'spoken' ? gone : part.kind === 'typed' ? stays : undefined }));
    }
    const sounding = segments.find((s) => s.id === playing);
    if (!sounding) return null;
    return [{ text: text.slice(0, sounding.start) }, { text: text.slice(sounding.start, sounding.end), style: { backgroundColor: withAlpha(accent.base, 0.24) } },
      { text: text.slice(sounding.end) }].filter((part) => part.text);
  }, [editing, removingSegment, segments, playing, text, theme]);
  // Transcrição desta tela ou de uma montagem anterior da mesma conversa ainda no ar.
  const busyVoice = transcribing || dictation?.status === 'pending';
  const voiceActive = micStarting || gravando || busyVoice;
  const voiceRecipients = JSON.stringify([sendToPair, [...(pairPeers ?? [])].sort()]);
  // Parar a gravação não aguarda onFim: só a aplicação do mesmo ditado libera o envio.
  deferVoiceSendRef.current = (mode) => {
    if (micStartingRef.current) {
      setError((current) => current || m.composer_voice_starting());
      return true;
    }
    // O cru já está no campo: o Enviar espera o organizado, salvo se a pessoa mexeu no trecho.
    const inField = !voiceActive && !transcribingRef.current;
    const organizing = organizingDictations(draftRef.current);
    if (inField && !organizing.length) return false;
    if (voiceSendRef.current && !voiceSendRef.current.cancelled) return true;
    cancelarAuto();
    if (sendingRef.current || isSubmitting(origin.serverId, origin.name) || uploading || blockedRef.current || submissionBlocksSend || editing
      || !mountedRef.current || !activeRef.current || !navigation.isFocused()) {
      if (mountedRef.current) setError((current) => current || m.composer_voice_send_cancelled());
      return true;
    }
    try {
      const snapshot = readDraft(origin.serverId, origin.name);
      const voice = readDictation(origin.serverId, origin.name);
      const target = recordingTargetRef.current;
      const pendingVoice = voice?.status === 'pending' ? voice : null;
      const revision = pendingVoice?.draftRevision ?? target?.snapshot.revision;
      const voiceTranscript = pendingVoice ? pendingVoice.transcript : target?.snapshot.transcript;
      if (!snapshot || (!inField && (snapshot.revision !== revision
        || (voiceTranscript !== null && voiceTranscript !== transcriptRef.current)))) {
        setError(m.native_dictation_draft_changed());
        return true;
      }
      const server = useServers.getState().servers.find((s) => s.id === origin.serverId);
      if (!server) throw new Error(m.chat_servidor_removido());
      const intent: VoiceSendIntent = { mode, draft: snapshot, server: { ...server }, recipients: voiceRecipients,
        generation: activityGenerationRef.current, dictationId: pendingVoice?.id ?? null, cancelled: false, stopping: gravando,
        inField, organizing };
      voiceSendRef.current = intent;
      setWaitingVoiceSend(true);
      voiceSendTimerRef.current = setTimeout(() => {
        if (voiceSendRef.current === intent) cancelVoiceSend();
      }, VOICE_SEND_TIMEOUT_MS);
      if (gravando) void parar('botao').then(() => {
        intent.stopping = false;
        // onFim marca a transcrição antes de copiar o áudio; a parada sozinha não garante resultado.
        if (voiceSendRef.current === intent && !intent.cancelled && !transcribingRef.current && !intent.dictationId) cancelVoiceSend();
      }).catch((e: unknown) => {
        cancelVoiceSend(false);
        if (mountedRef.current) setError(e instanceof Error ? e.message : m.composer_falha_gravacao());
      });
    } catch (e) {
      cancelVoiceSend();
      setError(e instanceof Error ? e.message : m.composer_falha_envio());
    }
    return true;
  };
  const showSubmissionCard = !!submission && submission.status !== 'sending' && !sending && !isSubmitting(origin.serverId, origin.name) && !editing;
  const canSend = (hasContent || voiceActive) && !micStarting && !waitingVoiceSend && !sending && !uploading && !readBlocked && !submissionBlocksSend;
  const showTextSteer = state === 'working' && (isCodex || isAgy || (isClaude && headless))
    && (!!text.trim() || voiceActive) && !text.trimStart().startsWith('/') && !editing && !(sendToPair && pairPeers?.length);
  const canSteerText = showTextSteer && canSend && !pendingAttachments.length;
  const handleSteerText = useCallback(async (voiceReady = false) => {
    if ((!voiceReady && !canSteerText) || sendingRef.current || isSubmitting(origin.serverId, origin.name)
      || micStartingRef.current || attachmentsRef.current.length || chat.use.getState().queueEdit
      || chat.use.getState().stateEvent?.state !== 'working' || !(isCodex || isAgy || (isClaude && headless))
      || (sendToPair && pairPeers?.length) || !activeRef.current || !navigation.isFocused()) {
      if (voiceReady) setError((current) => current || m.composer_voice_send_cancelled());
      else if (micStartingRef.current) setError((current) => current || m.composer_voice_starting());
      return;
    }
    if (!voiceReady && deferVoiceSendRef.current('steer')) return;
    if (transcribingRef.current || voiceActive) {
      if (voiceReady) setError((current) => current || m.composer_voice_send_cancelled());
      return;
    }
    if (!canSendTo(origin.serverId) && !(await ensureAiConsent())) return;
    const value = textRef.current;
    if (!value.trim() || value.trimStart().startsWith('/') || blockedRef.current || !persistText(value)) {
      if (voiceReady) setError((current) => current || m.composer_voice_send_cancelled());
      return;
    }
    const revision = draftRef.current!.revision;
    // As citações da bandeja vão antes do texto, como no Enviar; só saem da bandeja quando o envio dá certo.
    const sentRefs = refsForMessage(contextRefsSnapshot(refsKey), value);
    const body = sentRefs.length ? composeWithContextRefs(sentRefs, value) : value;
    sendingRef.current = true;
    versionRequestRef.current++;
    setSending(true);
    setError('');
    limparUndo();
    cancelarAuto();
    revealOnSend(origin.serverId, origin.name);
    try {
      // O `/steer` do agy com terminal só aperta o Alt+M da fila da TUI, sem levar o texto: ele vai pelo `/input` com
      // `steer`, como no desktop.
      await chat.send(body, revision, isAgy && !headless ? { kind: 'direct', terminalClaude: true } : 'steer');
      if (sentRefs.length) removeSentContextRefs(refsKey, sentRefs);
      closeDictation();
    } catch (e) {
      setError(e instanceof Error ? e.message : m.composer_falha_envio());
    } finally {
      sendingRef.current = false;
      setSending(false);
    }
  }, [canSteerText, origin, chat, persistText, limparUndo, cancelarAuto, closeDictation, isCodex, isClaude, headless, sendToPair, pairPeers, voiceActive, navigation, isAgy, refsKey]);

  useEffect(() => {
    const intent = voiceSendRef.current;
    if (!intent || intent.cancelled) return;
    try {
      const latest = readDraft(origin.serverId, origin.name);
      const voice = readDictation(origin.serverId, origin.name);
      const applied = intent.inField || (!!intent.dictationId && latest?.dictationId === intent.dictationId);
      // O motivo já está na tela: sem o aviso de envio cancelado por cima.
      if (latest?.dictations?.some((d) => d.issue && (d.id === intent.dictationId || intent.organizing.includes(d.id)))) {
        cancelVoiceSend(false);
        return;
      }
      // A linha do áudio já diz que ele não virou texto.
      if (voice?.status === 'failed' && voice.id === intent.dictationId) { cancelVoiceSend(false); return; }
      const server = useServers.getState().servers.find((s) => s.id === origin.serverId);
      if (!mountedRef.current || !activeRef.current || !navigation.isFocused() || editing
        || intent.generation !== activityGenerationRef.current || intent.recipients !== voiceRecipients
        || !server || server.baseUrl !== intent.server.baseUrl || server.token !== intent.server.token
        || !latest || latest.transcript !== intent.draft.transcript || transcript !== intent.draft.transcript
        || latest.revision !== intent.draft.revision + (applied && !intent.inField ? 1 : 0)
        || !sameAttachments(latest.attachments, intent.draft.attachments)
        || (voice?.id === intent.dictationId && !!voice.issue)) {
        cancelVoiceSend();
        return;
      }
      if (!applied) {
        if (!voiceActive && !transcribingRef.current && !intent.stopping) cancelVoiceSend();
        return;
      }
      if (voiceActive || transcribingRef.current || text !== latest.text || organizingDictations(latest).length) return;
      // Consumir antes de chamar o envio: um segundo aviso do mesmo ditado não pode repetir.
      cancelVoiceSend(false);
      if (intent.mode === 'steer') void handleSteerText(true);
      else void handleSend(true);
    } catch (e) {
      cancelVoiceSend();
      setDraftIssue(e instanceof Error ? e.message : m.draft_read_error());
    }
  }, [draftUpdate, text, voiceActive, waitingVoiceSend, transcript, voiceRecipients, editing, originServer,
    origin, navigation, handleSend, handleSteerText, cancelVoiceSend]);
  // Sem terminal, pergunta pendente só tem saída pelo Parar (não há pane para mandar Esc).
  const canInterrupt = state === 'working' || (headless && state === 'awaiting_input');
  // Parar pede o campo vazio; com texto, Orientar (quando disponível) fica ao lado de Enviar.
  const showStop = !!onStop && canInterrupt && !hasContent && !voiceActive && !editing;
  const showSend = editing || !showStop || hasContent || sending || uploading || filaCount > 0;
  // Em edição o botão é o Atualizar: só o texto conta, e uma ação da fila por vez.
  const canSubmit = queueEdit ? canUpdateQueueEdit(text, queueEdit.refs) && !queueBusy : canSend;
  const queueFeedback = queueNotice ?? queueError;
  // A edição da fila troca só o texto: anexo e ditado esperam a volta do rascunho.
  const attachBlocked = uploading || sending || gravando || editing;
  const micBlocked = micStarting || transcribing || sending || (!!dictation && !gravando) || editing;

  const confirmStop = useCallback(() => {
    Alert.alert(m.composer_interromper_claude(), m.composer_interromper_msg(), [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.composer_interromper(), style: 'destructive', onPress: () => {
        void Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Medium);
        onStop?.();
      } },
    ]);
  }, [onStop]);

  // ── Comandos: lista da folha e sugestões em linha enquanto a palavra sob o cursor é `/nome` ──
  // Cursor movido pelo app (`selection`) vale até o campo devolver o dele.
  const sel = selection ?? caret;
  const caretPos = !sel ? text.length : sel.start === sel.end ? Math.min(sel.end, text.length) : -1;
  const slashToken = useMemo(() => slashTokenAt(text, caretPos), [text, caretPos]);
  const slashQuery = slashToken?.query ?? null;
  const { commands, error: commandsError, retry: retryCommands } = useSessionCommands(serverId, name, provider, commandSheetOpen || slashQuery !== null);
  const suggestions = useMemo(() => slashMatches(commands ?? [], slashQuery), [commands, slashQuery]);

  const replaceText = useCallback((next: string, cursor = next.length) => {
    textRef.current = next;
    persistText(next);
    setText(next);
    setSelection({ start: cursor, end: cursor });
  }, [persistText]);

  // ── Menção `@` unificada (sessões vivas + arquivos do projeto) ──
  const mentionMatch = useMemo(() => (slashToken || editing ? null : mentionQueryAt(text, caretPos)), [slashToken, editing, text, caretPos]);
  const mentionQuery = mentionMatch?.query ?? null;
  const allServers = useServers((s) => s.servers);
  const hostServer = useMemo(() => allServers.find((x) => x.id === serverId) ?? null, [allServers, serverId]);
  const { identities: mentionIdentities } = useIdentities(mentionQuery !== null ? allServers : []);
  const { sessions: mentionSessions, offlineMachines: mentionOffline, loading: mentionSessionsLoading } = useSessionMentionCandidates({
    hostServerId: serverId,
    identities: mentionIdentities,
    excludeSessionName: name,
    allowRemote: !hostServer?.invite,
    query: mentionQuery,
  });
  const [fileMentions, setFileMentions] = useState<FileMentionState>({ paths: [], loading: false, error: '' });
  useEffect(() => {
    const q = mentionQuery?.trim() ?? '';
    if (mentionQuery === null || !q || !hostServer) {
      setFileMentions({ paths: [], loading: false, error: '' });
      return;
    }
    let cancelled = false;
    setFileMentions((prev) => ({ ...prev, loading: true, error: '' }));
    const timer = setTimeout(() => {
      searchFiles(name, q, 'names', hostServer)
        .then((res) => {
          if (cancelled) return;
          const paths = (res.hits ?? []).slice(0, 8).map((h) => h.path);
          setFileMentions({ paths, loading: false, error: '' });
        })
        .catch((err) => {
          if (cancelled) return;
          setFileMentions({ paths: [], loading: false, error: formataErro(err) ?? '' });
        });
    }, 150);
    return () => { cancelled = true; clearTimeout(timer); };
  }, [mentionQuery, hostServer, name]);

  // ── Modelos: escolher um chama um subagente nele ──
  const agentModels = useAgentModels(hostServer, mentionQuery !== null);
  const modelGroups = useMemo(() => {
    const { agents = [], loading = [], failed = [] } = agentModels?.data ?? {};
    return modelMentionGroups(agents, mentionQuery ?? '', [...loading, ...failed]);
  }, [agentModels?.data, mentionQuery]);
  const pickModelMention = useCallback((choice: ModelMention) => {
    if (!mentionMatch) return;
    const ref = modelRefFrom(choice, contextRefsSnapshot(refsKey));
    const current = textRef.current;
    const after = current.slice(mentionMatch.end);
    const insert = after.startsWith(' ') ? ref.token : `${ref.token} `;
    replaceText(`${current.slice(0, mentionMatch.start)}${insert}${after}`, mentionMatch.start + ref.token.length + 1);
    addModelContextRef(refsKey, ref);
  }, [mentionMatch, refsKey, replaceText]);
  const removeModel = useCallback((ref: DraftContextRef) => {
    let next = textRef.current;
    // De trás para a frente: tirar um trecho não desloca os de antes.
    for (const span of modelRefSpans(next, contextRefsSnapshot(refsKey)).reverse()) {
      if (span.ref.draftId !== ref.draftId) continue;
      next = next.slice(0, span.start) + next.slice(next[span.end] === ' ' ? span.end + 1 : span.end);
    }
    if (next !== textRef.current) replaceText(next);
  }, [refsKey, replaceText]);

  const pickSessionMention = useCallback((candidate: RankedSessionMention) => {
    if (!mentionMatch) return;
    const existing = contextRefsSnapshot(refsKey)
      .filter((r): r is Extract<DraftContextRef, { kind: 'session' }> => r.kind === 'session')
      .map((r) => ({ token: r.token, target: r.target, name: r.name, machine: r.machine || null, machine_label: r.machineLabel || null }));
    const inserted = insertSessionMention(textRef.current, mentionMatch, candidate, existing);
    if (inserted.limited || !inserted.mention) return;
    replaceText(inserted.text, inserted.cursor);
    addSessionContextRef(refsKey, {
      kind: 'session',
      target: candidate.target,
      name: candidate.name,
      machine: candidate.machine ?? '',
      machineLabel: inserted.mention.machine_label ?? '',
      token: inserted.mention.token,
      comment: '',
    });
  }, [mentionMatch, refsKey, replaceText]);

  const pickFileMention = useCallback((path: string) => {
    if (!mentionMatch) return;
    const token = path.includes(' ') ? `@"${path}"` : `@${path}`;
    const current = textRef.current;
    const after = current.slice(mentionMatch.end);
    const insert = after.startsWith(' ') ? token : `${token} `;
    const next = `${current.slice(0, mentionMatch.start)}${insert}${after}`;
    replaceText(next, mentionMatch.start + insert.length + (after.startsWith(' ') ? 1 : 0));
  }, [mentionMatch, replaceText]);

  const removeSessionToken = useCallback((token: string) => {
    if (!token) return;
    const all = contextRefsSnapshot(refsKey)
      .filter((r): r is Extract<DraftContextRef, { kind: 'session' }> => r.kind === 'session' && Boolean(r.token))
      .map((r) => ({ token: r.token, target: r.target, name: r.name, machine: r.machine || null, machine_label: r.machineLabel || null }));
    const target = all.find((m) => m.token === token)?.target ?? token;
    const list = all.some((m) => m.target === target) ? all : [...all, { token, target, name: target, machine: null, machine_label: null }];
    const next = removeSessionMention(textRef.current, list, target).text;
    if (next !== textRef.current) replaceText(next, next.length);
  }, [refsKey, replaceText]);

  // Toda saída da edição devolve o campo aqui (o store não alcança o campo): o texto que a saída deixou em
  // `queueEditExit` ou, sem ele, o rascunho de antes dela. A reconciliação de menções da bandeja fica suspensa
  // durante a edição da fila e só roda depois que o campo volta a representar o rascunho.
  const lastEditRef = useRef<QueueEdit | null>(null);
  useEffect(() => {
    const prev = lastEditRef.current;
    lastEditRef.current = queueEdit;
    if (prev && !queueEdit) {
      const exit = chat.use.getState().queueEditExit;
      if (exit !== null) chat.use.setState({ queueEditExit: null });
      const next = exit ?? prev.savedDraft;
      replaceText(next, next.length);
      reconcileSessionContextRefs(refsKey, next);
      return;
    }
    if (!queueEdit) {
      reconcileSessionContextRefs(refsKey, text);
    }
  }, [queueEdit, replaceText, chat, refsKey, text]);

  // A mensagem saiu da fila durante a edição (entregue, orientada ou apagada noutro aparelho).
  useEffect(() => {
    if (!queueEdit) return;
    const left = queueEditLeft(queueEdit, queueList, textRef.current);
    if (!left) return;
    chat.dropQueueEdit(left.composerText);
    setQueueNotice(m.queue_entry_gone());
  }, [queueList, queueEdit, chat]);

  // Sair da conversa no meio da edição: o rascunho guardado é o de antes dela e volta na próxima abertura.
  useEffect(() => () => {
    if (chat.use.getState().queueEdit) chat.dropQueueEdit();
  }, [chat]);

  useEffect(() => {
    if (!queueNotice) return;
    const timer = setTimeout(() => setQueueNotice(null), 5000);
    return () => clearTimeout(timer);
  }, [queueNotice]);

  const handleQueueEdit = useCallback((id: string) => {
    versionRequestRef.current++;
    const next = chat.startQueueEdit(id, textRef.current);
    replaceText(next, next.length);
  }, [chat, replaceText]);

  // Preenche `/nome ` para a pessoa digitar o argumento. Texto já escrito (que não é o próprio
  // comando sendo digitado) fica como argumento, em vez de sumir.
  const fillCommand = useCallback((cmdName: string) => {
    const kept = soComando(textRef.current) ? '' : textRef.current.trim();
    replaceText(kept ? `/${cmdName} ${kept}` : `/${cmdName} `);
  }, [replaceText]);

  // Comando sem argumento sai na hora, como o PWA: sem eco na conversa nem rascunho.
  const runCommand = useCallback(async (cmd: string) => {
    if (!canSendTo(origin.serverId) && !(await ensureAiConsent())) return;
    if (soComando(textRef.current)) replaceText('');
    const btw = isClaude ? sideQuestionOf(cmd) : null;
    if (btw !== null) { setSideQuestion(btw); return; }
    const server = useServers.getState().servers.find((s) => s.id === origin.serverId);
    if (!server) { setError(m.chat_servidor_removido()); return; }
    setError('');
    revealOnSend(origin.serverId, origin.name);
    try {
      await sendInputForServer(server, origin.name, cmd);
    } catch (e) {
      setError(e instanceof Error ? e.message : m.composer_falha_envio());
    }
  }, [replaceText, isClaude, origin]);

  const openSelector = useCallback((which: 'model' | 'effort' | 'mode' | 'account' | 'usage') => {
    setSelectorRequest((cur) => ({ which, n: (cur?.n ?? 0) + 1 }));
  }, []);
  useEffect(() => {
    if (!settingsRequest || lastSettingsRequest.current === settingsRequest.n) return;
    lastSettingsRequest.current = settingsRequest.n;
    openSelector(settingsRequest.which);
    // A tela larga o pedido para ele não voltar ao remontar o Composer.
    onSettingsRequestConsumed?.(settingsRequest.n);
  }, [settingsRequest, onSettingsRequestConsumed, openSelector]);

  // Sugestão tocada: model/effort abrem o seletor; com argumento, destrutivo ou no Codex preenche
  // para revisar; o resto envia direto.
  const handleSuggestPick = useCallback((c: CommandInfo) => {
    if ((!isCodex || c.source === 'builtin') && (c.name === 'model' || c.name === 'effort')) {
      replaceText('');
      openSelector(c.name);
      return;
    }
    if (isCodex || c.argumentHint || c.destructive) { fillCommand(c.name); return; }
    void runCommand('/' + c.name);
  }, [isCodex, replaceText, openSelector, fillCommand, runCommand]);

  // No meio do texto a sugestão só completa o nome: o resto da mensagem fica, e nada é enviado.
  const pickSlash = useCallback((c: CommandInfo) => {
    if (!slashToken || slashToken.whole) { handleSuggestPick(c); return; }
    const next = replaceSlashToken(textRef.current, slashToken, c.name);
    replaceText(next.text, next.cursor);
  }, [slashToken, handleSuggestPick, replaceText]);

  const handleKeyPress = useCallback(
    (ev: NativeSyntheticEvent<TextInputKeyPressEventData>) => {
      // Enter envia só no web (no celular é quebra de linha). O shiftKey vem do evento do DOM que o
      // react-native-web repassa em nativeEvent — o tipo do RN não o declara.
      const nat: TextInputKeyPressEventData = ev.nativeEvent;
      const shift = 'shiftKey' in nat && Boolean((nat as { shiftKey?: boolean }).shiftKey);
      if (nat.key === 'Enter' && !shift && Platform.OS === 'web') {
        // Sem isto o Enter TAMBÉM insere a quebra de linha, que corre contra o setText('') do envio.
        ev.preventDefault();
        void handleSend();
      }
    },
    [handleSend],
  );

  // A seleção vira cópia do app antes de entrar no rascunho: a original pode sumir do cache do picker.
  const adoptPicked = useCallback(async (picked: PendingAttach) => {
    let kept: DraftAttachment;
    try {
      kept = await retainDraftAttachment(withoutUpload(picked));
    } catch (e) {
      setError(e instanceof Error && e.message ? e.message : m.draft_write_error());
      return;
    }
    const next = [...attachmentsRef.current, { ...kept, size: picked.size }];
    if (!persistDraft({ attachments: next })) {
      dropCopy(kept.uri);
      return;
    }
    setPendingAttachments(next);
  }, [persistDraft, setPendingAttachments]);

  // A cópia do anexo é na hora: o original pode sumir do cache do picker. O aviso da IA vem já na
  // escolha, e o efeito de upload só sobe o anexo depois do aceite.
  const handlePicked = useCallback((picked: PickedAttachment) => {
    setError('');
    void adoptPicked(picked);
    if (!hasAiConsent()) void ensureAiConsent();
  }, [adoptPicked]);

  // O que veio do Compartilhar do sistema: sai da espera só depois de gravado no rascunho.
  const intakeKey = sharedKey(serverId, name);
  const shared = useSharedIntake((s) => s.waiting[intakeKey]);
  useEffect(() => {
    if (!shared || readBlocked || editing) return;
    const attachments = [...attachmentsRef.current, ...shared.files];
    const next = shared.text ? joinDrafts(textRef.current, shared.text) : undefined;
    if (!persistDraft({ attachments, text: next })) return;
    setPendingAttachments(attachments);
    if (next !== undefined) handleChangeText(next);
    clearShared(intakeKey);
    if (shared.files.length && !hasAiConsent()) void ensureAiConsent();
  }, [shared, readBlocked, editing, intakeKey, persistDraft, setPendingAttachments, handleChangeText]);

  // Colar imagens ou arquivos no campo os acrescenta aos anexos, como o paste do PWA.
  const handlePaste = useCallback((files: PastedFile[], erro: string | null) => {
    if (erro) { setError(formataErro(erro) ?? erro); return; }
    for (const f of files) handlePicked(fromPastedFile(f));
  }, [handlePicked]);

  // O menu de segurar do campo no iOS não oferece Colar: o "+" cola pela área de transferência.
  const handleClipboardPaste = useCallback(async () => {
    try {
      const pasted = await readClipboard();
      if (pasted && typeof pasted !== 'string') { handlePicked(pasted); return; }
      if (!pasted) { setError(m.composer_colar_vazio()); return; }
      const current = textRef.current;
      const start = Math.min(caret?.start ?? current.length, current.length);
      const at = { start, end: Math.min(Math.max(caret?.end ?? current.length, start), current.length) };
      const next = current.slice(0, at.start) + pasted + current.slice(at.end);
      handleChangeText(next);
      const end = at.start + pasted.length;
      setSelection({ start: end, end });
    } catch (e) {
      setError(e instanceof Error && e.message ? e.message : m.composer_colar_falhou());
    }
  }, [handlePicked, handleChangeText, caret]);

  const router = useRouter();

  const handleRemoveAttach = useCallback((uri: string) => {
    const next = attachmentsRef.current.filter((a) => a.uri !== uri);
    if (next.length === attachmentsRef.current.length || !persistDraft({ attachments: next })) return;
    dropUpload(uri);
    dropCopy(uri);
    setPendingAttachments(next);
  }, [persistDraft, setPendingAttachments, dropUpload]);

  useEffect(() => {
    return () => {
      if (undoTimerRef.current) clearTimeout(undoTimerRef.current);
      if (autoTimerRef.current) clearInterval(autoTimerRef.current);
    };
  }, []);

  // Linha do app de PC: + e microfone sem moldura à esquerda; o chip da sessão e o Enviar
  // fecham a linha. Com o Orientar, o chip encolhe o nome do modelo mas nada sai, como no PWA.
  const actions = (
    <ComposerActions
      tour
      attach={{ onPress: () => setAttachMenuOpen(true), disabled: attachBlocked, busy: uploading }}
      mic={{ onPress: () => void handleMicPress(), disabled: micBlocked, busy: busyVoice, recording: gravando,
        styleLabel: dictationStyle, onStyle: () => setStyleMenuOpen(true) }}
      settings={<SessionSettingsButton tourAnchor="composer-model" serverId={serverId} name={name} provider={provider} headless={headless} openRequest={selectorRequest} />}
      afterSettings={<>
        {/* Parar: só o quadrado vermelho, sem círculo em volta, como no PC. */}
        {showStop ? (
          <Pressable
            onPress={confirmStop}
            disabled={stopping}
            hitSlop={5}
            style={({ pressed }) => [styles.roundBtn, pressed && styles.iconBtnPressed, stopping && styles.iconBtnDisabled]}
            accessibilityLabel={m.composer_parar()}
            accessibilityRole="button"
            accessibilityState={{ disabled: stopping, busy: stopping }}
          >
            {stopping ? (
              <ActivityIndicator size="small" color={theme.tokens.status.error} />
            ) : (
              <View style={[styles.stopMark, { backgroundColor: theme.tokens.status.error }]} />
            )}
          </Pressable>
        ) : null}
        {showTextSteer ? (
          <Pressable
            onPress={() => void handleSteerText()}
            disabled={!canSteerText}
            hitSlop={7}
            accessibilityRole="button"
            accessibilityLabel={m.composer_steer_current_text()}
            accessibilityHint={m.codex_orientar_ajuda()}
            accessibilityState={{ disabled: !canSteerText, busy: waitingVoiceSend || sending }}
            style={({ pressed }) => [styles.steerBtn, { backgroundColor: pressed ? theme.tokens.bg.hover : theme.tokens.fillSubtle }, !canSteerText && styles.iconBtnDisabled]}
          >
            <Text style={[styles.steerText, { color: theme.tokens.accent.base }]}>{m.codex_orientar()}</Text>
          </Pressable>
        ) : null}
      </>}
      send={{ visible: showSend, onPress: () => void handleSend(), disabled: !canSubmit,
        busy: editing ? queueBusy : waitingVoiceSend || sending || uploading, editing, count: filaCount,
        label: editing ? m.queue_panel_update_aria() : m.composer_enviar_mensagem(),
        hint: filaCount > 0 ? m.composer_fila_contagem({ n: filaCount }) : undefined }}
      modeMenu={modeMenu}
    />
  );

  // Campo em linha própria: dividindo a linha com os botões ele ficava só com a sobra.
  const field = (
    <ComposerInput
      ref={inputRef}
      accessible
      accessibilityLabel={m.composer_mensagem()}
      value={text}
      onChangeText={handleInputChangeText}
      placeholder={busyVoice && !repeating ? m.composer_transcrevendo_audio()
        : subagent ? m.subagent_composer()
        : provider ? m.composer_mensagem_para({ nome: providerName(provider as Provider) }) : m.composer_mensagem()}
      onKeyPress={handleKeyPress}
      selection={selection}
      onSelectionChange={(e) => {
        setSelection(undefined);
        setCaret(e.nativeEvent.selection);
      }}
      onFocus={() => { ignoreDismissChangesRef.current = false; setFocado(true); }}
      onBlur={() => setFocado(false)}
      onPaste={handlePaste}
      recording={gravando}
      rms={rms}
      onCancelRecording={handleCancelRecording}
      limit={limit}
      marks={marks}
    />
  );

  const below = (
    <>
      {removing !== null && !editing ? (
        <DictationRemoveCard number={numberShown(removing)}
          text={!removingSegment ? null : removingSegment.typed.length ? 'typed' : 'spoken'}
          onRemove={(withText) => handleRemoveDictation(removing, withText, numberShown(removing))} onCancel={() => setRemoving(null)} />
      ) : null}
      {/* Outro caminho pode mexer no texto (ditado repetido, envio recuperado, letra): desfazer apagaria o que entrou. */}
      {removed && removed.text === text && !editing && !voiceActive ? (
        <DictationNote icon="Undo2" action={m.comum_desfazer()} onPress={handleUndoRemove}>
          {removed.number === null ? (removed.withText ? m.dictation_removed_both() : m.dictation_removed_audio())
            : removed.withText ? m.dictation_removed_both_n({ n: removed.number }) : m.dictation_removed_audio_n({ n: removed.number })}
        </DictationNote>
      ) : null}
      {limitStop !== null && removing === null && !editing && !voiceActive ? (
        <DictationNote icon="Mic" action={m.dictation_continue()} onPress={() => void handleMicPress()}>
          {m.dictation_limit_stopped({ time: formatCountdown(Math.round(limitStop / 1000)) })}
        </DictationNote>
      ) : null}
      {(audios.length > 0 || switchable) && removing === null && !editing ? (
        <DictationAudios audios={audios} playing={playing} disabled={sending || gravando || busyVoice} onRemove={setRemoving}
          onPlay={(id) => { setPlaying(id); setHeard(id); }} onStop={(id) => setPlaying((current) => (current === id ? null : current))}
          versionNumber={switchable ? numberShown(switchable.id) : null}
          version={switchable ? { current: switchable.applied, options: versions, busy: revising !== null || dictationOrganizing(switchable.id),
            disabled: revising !== null || dictationOrganizing(switchable.id) || busyVoice || gravando, onPick: (version) => void handleVersion(switchable.id, version) } : null} />
      ) : null}

      {!editing ? (
        <VoiceAttachments voices={voices} busy={repeating ? m.dictation_retrying() : null}
          label={silentVoices ? m.composer_transcricao_vazia() : m.dictation_goes_as_audio()} disabled={sending || gravando || (busyVoice && !repeating)}
          retryDisabled={sending || gravando || micStarting || busyVoice || !!dictation} onRetry={() => void handleRetryVoices()} onRemove={handleRemoveVoice}
          onUndo={deleted ? () => undoDiscard(deleted.id) : null} />
      ) : null}

      {/* Recuperar ditado, envio ou rascunho mexe no rascunho guardado: espera a edição da fila acabar. */}
      {dictation && !busyVoice && !editing ? (
        <View style={styles.dictationRecovery}>
          <Text style={[styles.dictationMessage, { color: theme.tokens.text.secondary }]}
            accessibilityRole={dictation.status === 'failed' ? 'alert' : undefined}
            accessibilityLiveRegion={dictation.status === 'failed' ? 'assertive' : 'polite'}>
            {dictationMessage}
          </Text>
          <View style={styles.errorRow}>
          {dictationPlayer ? <AudioChip key={dictationPlayer.uri} {...dictationPlayer} onRemove={handleDiscardDictation} /> : null}
          {dictation.status === 'applied' ? null : dictation.text ? (
            <Pressable onPress={handleRecoverDictation} style={[styles.undoBtn, { borderColor: theme.tokens.border.subtle }]} accessibilityRole="button">
              <Text style={[styles.undoText, { color: theme.tokens.accent.base }]}>{m.composer_draft_recover()}</Text>
            </Pressable>
          ) : (
            <Pressable onPress={handleRetry} style={[styles.retryBtn, { borderColor: theme.tokens.border.subtle }]} accessibilityRole="button">
              <Text style={[styles.retryText, { color: theme.tokens.accent.base }]}>{m.composer_transcrever_de_novo()}</Text>
            </Pressable>
          )}
          <Pressable onPress={handleDiscardDictation} style={[styles.undoBtn, { borderColor: theme.tokens.border.subtle }]} accessibilityRole="button">
            <Text style={[styles.undoText, { color: theme.tokens.text.secondary }]}>{m.composer_draft_discard()}</Text>
          </Pressable>
          </View>
        </View>
      ) : null}

      {autoN !== null ? (
        <Pressable onPress={cancelarAuto} hitSlop={7} style={[styles.autoChip, { backgroundColor: theme.tokens.fillSubtle }]} accessibilityRole="button">
          <Text style={[styles.autoText, { color: theme.tokens.text.primary }]}>{m.composer_enviando_cancelar({ n: autoN })}</Text>
        </Pressable>
      ) : null}

      {/* Com as versões à vista, o "Cru" já desfaz a limpeza. */}
      {undo && !switchable && !editing ? (
        <View style={styles.undoRow}>
          <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.composer_ditado_limpo()}</Text>
          <Pressable onPress={handleUndo} style={[styles.undoBtn, { borderColor: theme.tokens.border.subtle }]} accessibilityRole="button">
            <Text style={[styles.undoText, { color: theme.tokens.accent.base }]}>{m.composer_desfazer_limpeza()}</Text>
          </Pressable>
        </View>
      ) : null}

      {error && (!dictation || busyVoice || editing || error !== dictationMessage) && !(showSubmissionCard && error === m.chat_envio_incerto()) ? (
        <View style={styles.errorRow}>
          <Text style={[styles.error, { color: theme.tokens.status.error }]} accessibilityRole="alert" accessibilityLiveRegion="assertive">{error}</Text>
        </View>
      ) : null}

      {draftIssue ? (
        <View style={styles.errorRow}>
          <Text style={[styles.error, { color: theme.tokens.status.error }]} accessibilityRole="alert" accessibilityLiveRegion="assertive">{draftIssue}</Text>
          {readBlocked ? (
            <Pressable onPress={handleRereadDraft} style={[styles.retryBtn, { borderColor: theme.tokens.border.subtle }]} accessibilityRole="button">
              <Text style={[styles.retryText, { color: theme.tokens.accent.base }]}>{m.composer_draft_read_again()}</Text>
            </Pressable>
          ) : null}
        </View>
      ) : null}

      {/* Em voo a mensagem já aparece no painel "Na fila": aqui só o resultado que pede ação. */}
      {showSubmissionCard && submission ? (
        <View style={styles.submissionCard}>
          <Text style={[styles.hint, { color: theme.tokens.text.muted }]} accessibilityLiveRegion="polite">
            {submission.status === 'rejected' ? m.composer_submission_rejected() : m.chat_envio_incerto()}
          </Text>
          <View style={styles.submissionActions}>
            <Pressable onPress={handleRecoverSubmission} style={[styles.undoBtn, { borderColor: theme.tokens.border.subtle }]} accessibilityRole="button">
              <Text style={[styles.undoText, { color: theme.tokens.accent.base }]}>{m.composer_draft_recover()}</Text>
            </Pressable>
            {submission.status === 'unknown' ? (<>
              <Pressable onPress={chat.retry} style={[styles.undoBtn, { borderColor: theme.tokens.border.subtle }]} accessibilityRole="button">
                <Text style={[styles.undoText, { color: theme.tokens.accent.base }]}>{m.composer_submission_check()}</Text>
              </Pressable>
              <Pressable onPress={handleSubmissionArrived} style={[styles.undoBtn, { borderColor: theme.tokens.border.subtle }]} accessibilityRole="button">
                <Text style={[styles.undoText, { color: theme.tokens.text.secondary }]}>{m.composer_submission_arrived()}</Text>
              </Pressable>
            </>) : null}
          </View>
        </View>
      ) : null}

      {/* Recuperável sem texto nem anexo não tem o que devolver. */}
      {recoverable && (recoverable.text.trim() || recoverable.attachments.length) && !editing ? (
        <View style={styles.undoRow}>
          <Text style={[styles.hint, styles.recoverText, { color: theme.tokens.text.muted }]} numberOfLines={2}>
            {m.composer_draft_previous({ text: [recoverable.text.trim().slice(0, 80),
              ...recoverable.attachments.flatMap((a) => (a.voiceId ? [voiceToSend(a.durationMs)] : []))].filter(Boolean).join(' · ') })}
          </Text>
          <Pressable onPress={handleRecoverDraft} style={[styles.undoBtn, { borderColor: theme.tokens.border.subtle }]} accessibilityRole="button">
            <Text style={[styles.undoText, { color: theme.tokens.accent.base }]}>{m.composer_draft_recover()}</Text>
          </Pressable>
          <Pressable onPress={handleDiscardDraft} style={[styles.undoBtn, { borderColor: theme.tokens.border.subtle }]} accessibilityRole="button">
            <Text style={[styles.undoText, { color: theme.tokens.text.secondary }]}>{m.composer_draft_discard()}</Text>
          </Pressable>
        </View>
      ) : null}

      <CommandSheet
        open={commandSheetOpen}
        onClose={() => setCommandSheetOpen(false)}
        commands={commands}
        error={commandsError}
        onRetry={retryCommands}
        fillOnly={isCodex}
        onCommand={(cmd) => void runCommand(cmd)}
        onFill={fillCommand}
        onOpenModelEffort={openSelector}
      />

      {/* Monta só aberta: o histórico da pergunta lateral é lido a cada abertura. */}
      {sideQuestion !== null ? (
        <SideQuestionSheet open serverId={serverId} name={name} question={sideQuestion} onClose={() => setSideQuestion(null)} />
      ) : null}

      <DictationStyleMenu open={styleMenuOpen} onClose={() => setStyleMenuOpen(false)} server={styleServer} />

      <AttachSheet
        open={attachMenuOpen}
        onClose={() => setAttachMenuOpen(false)}
        onPick={handlePicked}
        onError={setError}
        onPaste={() => { void handleClipboardPaste(); }}
        onSessionAttachments={() => router.push(`/s/${origin.serverId}/${origin.name}/attachments` as never)}
        onCommands={() => setCommandSheetOpen(true)}
        dictationStyle={{ label: dictationStyle, onPress: () => setStyleMenuOpen(true) }}
        sendToGroup={pairPeers?.length
          ? { label: m.composer_mandar_tambem({ n: pairPeers.join(', ') }), on: sendToPair, onPress: () => setSendToPair((c) => !c) }
          : undefined}
      />
    </>
  );

  return (
    <>
    <ComposerBox focused={focado || replySuggested} footer={actions} field={field} below={below} recording={gravando} lastMinute={limit?.lastMinute}>
        <OwnerAskBox serverId={serverId} name={name} disabled={sending || uploading || editing || readBlocked || submissionBlocksSend} onReply={answerOwnerAsk} />
        {/* Faixa de cima da caixa: o que espera a vez no Hangar e as ações por mensagem. */}
        <QueuePanel panel={queueList} locals={queueLocals} route={flightRoute(serverId, name)} origin={origin}
          editingId={queueEdit?.entryId ?? null} busy={queueBusy}
          onEdit={handleQueueEdit} onCancelEdit={chat.cancelQueueEdit}
          onSteer={chat.steerQueued} onRemove={chat.removeQueued} onMove={chat.moveQueued}
          reopen={deliveryStalled ? { serverId, name } : undefined} />
        {/* Fila da TUI do Kimi esperando o turno: diz quantas e dá a saída de mandar agora. */}
        {showSteer ? (
          <Pressable
            onPress={handleSteer}
            disabled={steering}
            hitSlop={7}
            accessibilityState={{ disabled: steering, busy: steering }}
            style={({ pressed }) => [styles.steerBtn, { backgroundColor: pressed ? theme.tokens.bg.hover : theme.tokens.fillSubtle }]}
            accessibilityLabel={m.composer_fila_aria()}
            accessibilityHint={m.composer_fila_titulo()}
            accessibilityRole="button"
          >
            <Icon name="Hourglass" size={13} color={theme.tokens.accent.base} />
            {!steering ? (
              <Text style={[styles.steerCount, { color: theme.tokens.text.secondary }]}>
                {`${m.composer_fila_contagem({ n: filaCount })} ·`}
              </Text>
            ) : null}
            <Text style={[styles.steerText, { color: theme.tokens.accent.base }]}>
              {steering ? m.askq_enviando() : m.composer_fila_acao()}
            </Text>
          </Pressable>
        ) : null}

        {queueFeedback ? <Text style={[styles.hint, { color: theme.tokens.text.secondary }]} accessibilityLiveRegion="polite">{queueFeedback}</Text> : null}
        {deliveryFeedback ? <Text style={[styles.hint, { color: deliveryFeedback.warning ? theme.tokens.status.warning : theme.tokens.text.secondary }]}
          accessibilityRole={deliveryFeedback.warning ? 'alert' : undefined} accessibilityLiveRegion="polite">{deliveryFeedback.text}</Text> : null}

        {/* Como o T3: a linha diz que o campo tem a mensagem da fila, e Cancelar devolve o rascunho. */}
        {editing ? (
          <View style={styles.undoRow}>
            <Icon name="Pencil" size={13} color={theme.tokens.accent.base} />
            <Text style={[styles.hint, styles.recoverText, { color: theme.tokens.text.secondary }]} accessibilityLiveRegion="polite">
              {m.queue_panel_editing()}
            </Text>
            <Pressable onPress={chat.cancelQueueEdit} disabled={queueBusy} hitSlop={7} style={styles.editCancel} accessibilityRole="button"
              accessibilityState={{ disabled: queueBusy }}>
              <Text style={[styles.undoText, { color: theme.tokens.accent.base }]}>{m.comum_cancelar()}</Text>
            </Pressable>
          </View>
        ) : null}

        {/* Mandar pro grupo liga e desliga no +; aqui só fica à vista enquanto está ligado, porque
            muda para quem a mensagem vai. */}
        {pairPeers?.length && sendToPair ? (
          <Pressable
            onPress={() => setSendToPair((current) => !current)}
            hitSlop={7}
            style={[styles.pairChip, { backgroundColor: sendToPair ? theme.tokens.accent.dim : theme.tokens.fillSubtle }]}
            accessibilityRole="switch"
            accessibilityState={{ checked: sendToPair }}
            accessibilityLabel={m.composer_mandar_grupo()}
            accessibilityHint={sendToPair ? m.composer_mandando_grupo() : m.composer_mandar_tambem({ n: pairPeers.join(', ') })}
          >
            <Icon name="ArrowLeftRight" size={14} color={sendToPair ? theme.tokens.accent.base : theme.tokens.text.secondary} />
            <Text style={[styles.pairChipLabel, { color: sendToPair ? theme.tokens.accent.base : theme.tokens.text.secondary }]} numberOfLines={1}>
              {sendToPair ? (pairPeers.length === 1 ? m.composer_pros_dois() : m.composer_pro_grupo()) : m.composer_mandar_tambem({ n: pairPeers.join(', ') })}
            </Text>
          </Pressable>
        ) : null}

        {refs.length && !editing ? (
          <ContextRefTray refs={refs} draftKey={refsKey} disabled={sending} onRemoveSessionToken={removeSessionToken} onRemoveModel={removeModel} />
        ) : null}
        {/* "Finalizar" leva ao campo depois que o modal sai da tela: focado antes, o iOS ignora. No
            Android o teclado só abre quando a janela do modal já devolveu o foco; antes disso o campo
            fica focado sem teclado, e o segundo pedido o abre. */}
        <CiteReplyModal draftKey={refsKey} onFinish={() => {
          setTimeout(() => inputRef.current?.focus(), 350);
          setTimeout(() => { if (!Keyboard.isVisible()) inputRef.current?.focus(); }, 900);
        }} />

        {/* A edição troca só o texto: os anexos do rascunho esperam a volta dele. */}
        {files.length === 1 && !editing ? (
          <AttachmentPreview attachment={files[0]} onRemove={() => handleRemoveAttach(files[0].uri)} disabled={sending} />
        ) : files.length > 1 && !editing ? (
          <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.attachStrip}>
            {files.map((a) => (
              <AttachmentPreview key={a.uri} attachment={a} onRemove={() => handleRemoveAttach(a.uri)} disabled={sending} style={styles.attachTile} />
            ))}
          </ScrollView>
        ) : null}


        <SessionMentionSuggest
          query={mentionQuery}
          sessions={mentionSessions}
          loading={mentionSessionsLoading}
          offlineMachines={mentionOffline}
          files={fileMentions}
          models={agentModels}
          modelGroups={modelGroups}
          onPickSession={pickSessionMention}
          onPickFile={pickFileMention}
          onPickModel={pickModelMention}
        />
        <SlashSuggest matches={suggestions} onPick={pickSlash}
          error={slashQuery !== null ? commandsError : ''} onRetry={retryCommands} />
    </ComposerBox>
    </>
  );
}

const styles = StyleSheet.create((theme) => ({
  // Chips acima da caixa (fila, par): a mesma silhueta do chip da sessão; hitSlop leva a 44 pt.
  steerBtn: {
    alignSelf: 'flex-start',
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    height: 30,
    borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2],
  },
  steerText: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
  },
  steerCount: {
    fontSize: theme.base.text.xs,
  },
  pairChip: {
    alignSelf: 'flex-start',
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    height: 30,
    maxWidth: 240,
    borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2],
  },
  pairChipLabel: {
    flexShrink: 1,
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
  },
  iconBtnPressed: {
    backgroundColor: theme.tokens.bg.hover,
  },
  iconBtnDisabled: {
    opacity: 0.5,
  },
  roundBtn: {
    width: 34,
    height: 34,
    borderRadius: theme.base.radius.full,
    alignItems: 'center',
    justifyContent: 'center',
  },
  stopMark: {
    width: 13,
    height: 13,
    borderRadius: theme.base.radius.xs,
  },
  autoChip: {
    minWidth: 44,
    height: 30,
    justifyContent: 'center',
    alignSelf: 'flex-start',
    borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2],
  },
  autoText: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
  },
  undoRow: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
  },
  recoverText: {
    flex: 1,
  },
  submissionCard: {
    gap: theme.base.space[2],
  },
  submissionActions: {
    flexDirection: 'row',
    flexWrap: 'wrap',
    gap: theme.base.space[2],
  },
  undoBtn: {
    minWidth: 44,
    minHeight: 44,
    justifyContent: 'center',
    borderWidth: 1,
    borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[1],
  },
  undoText: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
  },
  editCancel: {
    minHeight: 30,
    justifyContent: 'center',
    paddingHorizontal: theme.base.space[1],
  },
  error: {
    flexShrink: 1,
    fontSize: theme.base.text.xs,
    paddingHorizontal: theme.base.space[1],
  },
  dictationRecovery: { gap: theme.base.space[2] },
  dictationMessage: { fontSize: theme.base.text.sm, alignSelf: 'stretch' },
  errorRow: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    flexWrap: 'wrap',
  },
  retryBtn: {
    minWidth: 44,
    minHeight: 44,
    justifyContent: 'center',
    borderWidth: 1,
    borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[1],
  },
  retryText: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
  },
  attachStrip: {
    gap: theme.base.space[2],
  },
  attachTile: {
    width: 220,
  },
  hint: {
    fontSize: theme.base.text.xs,
    paddingHorizontal: theme.base.space[1],
  },
}));
