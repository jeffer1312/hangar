import { createContext, useCallback, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { AccessibilityInfo, ActivityIndicator, AppState, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import Animated, {
  Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withSpring, withTiming,
} from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { SettingsList } from '../../ui/SettingsList';
import { ComposerActions, ComposerBox, ComposerDock, ComposerInput, ComposerViewport } from '../../chat/ComposerField';
import { contextRefsPlainText, refsForMessage, replaceSlashToken, slashMatches, slashTokenAt, type CommandInfo, type PrewarmTicket, type Server } from '@hangar/core';
import { useNewChatCommands, type NewChatCommandSource } from '../../chat/newChatCommands';
import { SlashSuggest } from '../../chat/SlashSuggest';
import { SessionMentionSuggest } from '../../chat/SessionMentionSuggest';
import { useFieldMentions } from '../../chat/useFieldMentions';
import { useWriting } from '../../chat/useWriting';
import { FieldDictations } from '../../chat/FieldDictations';
import { VoiceAttachments } from '../../chat/VoiceAttachments';
import { AnchoredPanel } from '../../ui/AnchoredPanel';
import { Icon } from '../../ui/Icon';
import { Glass } from '../../ui/Glass';
import type { HomeScreen } from '../../stores/aparencia';
import { AttachSheet } from '../../ui/AttachSheet';
import { ContextRefTray } from '../../ui/ContextRefTray';
import { usePressScale } from '../../ui/pressScale';
import { DictationStyleMenu, useDictationStyleLabel } from '../ditado/EstiloPill';
import {
  contextRefsSnapshot, holdMentionRefs, openNewChatTray, reconcileSessionContextRefs, refsSeenFrom, removeSentContextRefs, saveNewChatTray, useContextRefsFor,
} from '../../stores/contextRefs';
import { joinDrafts, withoutUpload } from '../../stores/drafts';
import { clearShared, NEW_CONVERSATION, useSharedIntake } from '../../stores/sharedIntake';
import { isDemoServer } from '../../net/demo';
import {
  AttachmentStrip, createAttachmentSlot, dropCopy, updateSlot, useComposerAttachments, type AttachmentSlot,
} from '../attachments/composerAttachments';
import { superficie } from '../../theme/superficie';
import {
  adoptCandidate, attemptAttachments, attemptDictated, attemptMentions, beginAttempt, discardAttempt, recoverAttempt, restoreAttempt, restoreAttempts, sendFirstInput,
  useNewConversation, type NewConversationInput,
} from '../../stores/newConversation';
import { voiceLength, voiceToSend } from '../../stores/voiceRequest';
import { HomeIntroMark, HomeQuietMark } from './HomeAmbient';
import { useDictatedField } from './useDictatedField';
import { useHomeDictation } from './useHomeDictation';
import * as m from '@hangar/core/src/paraglide/messages';
import { TourHidden, useTourAnchor } from '../tour/TourAnchor';
import { reportTourAction } from '../tour/anchors';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useVoiceOrbShown, VOICE_ORB_COMPACT, VOICE_ORB_TALL, VoiceOrbSlot } from '../voice/VoiceOrbSlot';

const AnimatedPressable = Animated.createAnimatedComponent(Pressable);
const RISE_SPRING = { damping: 18, stiffness: 210, mass: 1 };

export type HomePresentation = {
  mode: HomeScreen;
  focusRequest: number;
  onNewConversation: (focus: boolean) => void;
  sessions: ReactNode;
};

type Props = {
  home?: HomePresentation;
  server: Server;
  destination: ReactNode;
  destinationPending: boolean;
  providerLabel: string;
  // Painel de pastas da pílula; `close` fecha o painel depois da escolha final.
  folderPanel: (close: () => void) => ReactNode;
  // Título acima da caixa, com a pasta tocável ("O que vamos fazer em [pasta]?").
  topPills: (openFolder: (opener: View | null) => void) => ReactNode;
  // Onde o agente trabalha, conta e terminal, numa linha acima da caixa.
  optionPills: ReactNode;
  providerChip: ReactNode;
  // Conversas antigas desta pasta que dá para continuar (hoje só o Codex lista).
  resume: { entries: { id: string; label: string }[]; busy: boolean; onPick: (id: string) => void } | null;
  notices: ReactNode;
  // Logo acima da linha de pílulas (a conta que a cota tirou, com o "abrir mesmo assim").
  optionNotice?: ReactNode;
  // null enquanto falta destino ou conta; o texto continua editável.
  body: NewConversationInput['body'] | null;
  // Reserva pré-aquecida do corpo atual; chamar para a renovação dela antes do POST.
  takePrewarm?: () => PrewarmTicket | null;
  // A criação falhou e a tela continua: volta a reservar.
  resumePrewarm?: () => void;
  blocked: boolean;
  // De onde vem a lista do `/` (conta e pasta escolhidas); null quando o agente não tem a lista sem sessão.
  commandSource?: NewChatCommandSource | null;
  // Distância fixa do topo da janela até a tela; sem ela o recuo do teclado é medido na janela.
  keyboardOffset?: number;
  // "Abrir na <máquina>" da regra de projeto: `server` encaminha o pedido para `at`, que a máquina informa como `machine`;
  // a tentativa, a primeira mensagem e a conversa ficam em `at`.
  forward?: { at: Server; machine: string } | null;
};

export { createAttachmentSlot, type AttachmentSlot };
/** Os anexos de uma tela de criação moram acima do form, que remonta na troca de máquina. */
export const AttachmentSlotContext = createContext<AttachmentSlot | null>(null);

function HistoryButton({ onPress, disabled, busy }: { onPress: () => void; disabled: boolean; busy: boolean }) {
  const { theme } = useUnistyles();
  const press = usePressScale();
  return (
    <AnimatedPressable
      onPress={onPress}
      onPressIn={press.onPressIn}
      onPressOut={press.onPressOut}
      disabled={disabled}
      hitSlop={5}
      accessibilityRole="button"
      accessibilityLabel={m.criar_retomar()}
      accessibilityState={{ disabled: !!disabled, busy: !!busy }}
      style={[styles.tool, press.style, disabled && styles.dim]}
    >
      {busy
        ? <ActivityIndicator size="small" color={theme.tokens.text.secondary} />
        : <Icon name="History" size={20} color={theme.tokens.text.secondary} />}
    </AnimatedPressable>
  );
}

export function NewConversation({
  server, destination, destinationPending, providerLabel, folderPanel,
  topPills, optionPills, providerChip, resume, notices, optionNotice, body, takePrewarm, resumePrewarm, blocked, keyboardOffset, home,
  commandSource = null, forward = null,
}: Props) {
  const collapsed = home?.mode === 'sessions';
  const parentPaused = useContext(WorkingMarkPaused);
  const launcherAnchor = useTourAnchor(home && collapsed ? 'home-new' : null);
  const input = useRef<TextInput>(null);
  const focusedRequest = useRef(0);
  const router = useRouter();
  const { theme } = useUnistyles();
  const serverId = (forward?.at ?? server).id;
  const attempt = useNewConversation((s) => s.attempts[serverId] ?? null);
  const issue = useNewConversation((s) => s.issues[serverId] ?? null);
  const busy = useNewConversation((s) => !!s.busy[serverId]);
  // Cursor movido pelo app (`selection`) vale até o campo devolver o dele, como no Composer.
  const [selection, setSelection] = useState<{ start: number; end: number } | undefined>();
  const field = useDictatedField(server, useCallback((at: number) => setSelection({ start: at, end: at }), []));
  const { text, setText } = field;
  const refsKey = useId();
  // Antes dos outros efeitos: a tentativa restaurada põe as menções dela por cima.
  useLayoutEffect(() => openNewChatTray(refsKey), [refsKey]);
  const providedSlot = useContext(AttachmentSlotContext);
  const ownSlot = useRef<AttachmentSlot | null>(null);
  const slot = providedSlot ?? (ownSlot.current ??= createAttachmentSlot());
  // A cópia que a tentativa guarda não é apagada ao remover (`heldByAttempt`, mais abaixo).
  const {
    attachments, copying, error: attachError, setError: setAttachError, pick, remove: removeAttachment, paste, pasteClipboard,
  } = useComposerAttachments(slot, { isHeld: (uri) => heldByAttempt(uri) });
  const [attachMenuOpen, setAttachMenuOpen] = useState(false);
  const [styleMenuOpen, setStyleMenuOpen] = useState(false);
  const [focused, setFocused] = useState(false);
  const [writing, setAtField] = useWriting();
  const dictationStyle = useDictationStyleLabel(server);
  const [sheet, setSheet] = useState<'folder' | 'resume' | null>(null);
  const resumeAnchor = useRef<View>(null);
  const sheetOpener = useRef<View | null>(null);
  // O painel de pasta sobe da linha acima da caixa, não do título no meio da tela: dali cabem várias pastas.
  const folderAnchor = useRef<View>(null);
  // Enviar só depois de ler a tentativa gravada: antes disso um toque poderia seguir a antiga.
  const [restored, setRestored] = useState(false);
  const mounted = useRef(true);
  const submitting = useRef(false);
  const [sending, setSending] = useState(false);
  const markSubmitting = (on: boolean) => { submitting.current = on; if (mounted.current) setSending(on); };

  // Abertura coreografada: roda ao montar e quando o app volta do segundo plano. Voltar de uma
  // conversa não reanima: a tela já aparece inteira durante o gesto, e zerar no fim dele pulava.
  // Só mexe em opacidade e posição: o toque vale desde o início.
  const reduced = useReducedMotion();
  const [intro, setIntro] = useState(() => ({ epoch: 1, at: Date.now() }));
  useEffect(() => {
    let last = AppState.currentState;
    const sub = AppState.addEventListener('change', (next) => {
      if (last === 'background' && next === 'active') setIntro((i) => ({ epoch: i.epoch + 1, at: Date.now() }));
      last = next;
    });
    return () => sub.remove();
  }, []);
  const rise = useSharedValue(reduced ? 1 : 0);
  const riseTop = useSharedValue(reduced ? 1 : 0);
  useEffect(() => {
    if (reduced) { rise.value = 1; riseTop.value = 1; return; }
    rise.value = 0;
    riseTop.value = 0;
    rise.value = withSpring(1, RISE_SPRING);
    riseTop.value = withDelay(80, withSpring(1, RISE_SPRING));
  }, [intro.epoch, reduced, rise, riseTop]);
  const riseStyle = useAnimatedStyle(() => ({
    opacity: Math.min(1, rise.value * 1.4),
    transform: [{ translateY: (1 - rise.value) * 28 }],
  }));
  const riseTopStyle = useAnimatedStyle(() => ({
    opacity: Math.min(1, riseTop.value * 1.4),
    transform: [{ translateY: (1 - riseTop.value) * 20 }],
  }));

  const dictation = useHomeDictation(server, (text, _serverId, spoken) => field.add(text, spoken), { screen: 'create', keepAudio: true });

  const expansion = useSharedValue(collapsed ? 0 : 1);
  const formHeight = useSharedValue(220);
  const launcherHeight = useSharedValue(56);
  useEffect(() => {
    const target = collapsed ? 0 : 1;
    expansion.value = reduced ? target : withTiming(target, { duration: 320, easing: Easing.out(Easing.cubic) });
  }, [collapsed, reduced, expansion]);
  const listStyle = useAnimatedStyle(() => ({ opacity: 1 - expansion.value, transform: [{ translateY: -60 * expansion.value }] }));
  const conversationStyle = useAnimatedStyle(() => ({ opacity: expansion.value, transform: [{ translateY: 40 * (1 - expansion.value) }] }));
  const frameStyle = useAnimatedStyle(() => ({ height: launcherHeight.value + (formHeight.value - launcherHeight.value) * expansion.value }));
  const formStyle = useAnimatedStyle(() => ({ opacity: expansion.value, transform: [{ translateY: 16 * (1 - expansion.value) }] }));
  const launcherStyle = useAnimatedStyle(() => ({ opacity: 1 - expansion.value }));

  useEffect(() => {
    if (!home) return;
    if (collapsed) { focusedRequest.current = home.focusRequest; input.current?.blur(); return; }
    if (home.focusRequest > focusedRequest.current && !dictation.gravando && !dictation.transcribing) {
      focusedRequest.current = home.focusRequest;
      input.current?.focus();
    }
  }, [home?.focusRequest, collapsed, dictation.gravando, dictation.transcribing]);
  useEffect(() => {
    // Voltar para a lista finaliza e transcreve; o microfone nunca continua escondido.
    if (collapsed && dictation.gravando) void dictation.stop();
  }, [collapsed, dictation.gravando, dictation.stop]);
  // O erro da visita anterior não espera a pessoa na volta.
  useEffect(() => { if (collapsed) dictation.dismissError(); }, [collapsed, dictation.dismissError]);
  // Uma linha só: a faixa da lista não cresce, ela troca de texto.
  const { voices } = dictation;
  const launcherLabel = dictation.busyText ?? (!voices.length ? m.home_new_conversation() : dictation.silent ? m.dictation_audio_kept()
    : voices.length > 1 ? m.dictation_to_send_n({ n: voices.length }) : voiceToSend(voices[0].durationMs));

  // A caixa sempre cabe acima do teclado: o teto do campo é o que sobra da área depois das pílulas,
  // do anexo, dos botões e de uma faixa do meio que segue arrastável para baixar o teclado.
  const [areaHeight, setAreaHeight] = useState(0);
  const [blockHeight, setBlockHeight] = useState(0);
  const [fieldHeight, setFieldHeight] = useState(0);
  const [fieldTop, setFieldTop] = useState(0);
  // A marca só entra se couber inteira no vazio acima do título.
  const [markRoom, setMarkRoom] = useState(0);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    restoreAttempts();
    const saved = restoreAttempt(serverId);
    // Texto com ACK não volta ao campo: descartar e enviar criaria outra conversa com ele.
    if (saved?.phase === 'sent') { if (field.ref.current.text === saved.text) field.clear(); }
    else if (saved) {
      const { spans, dictations } = attemptDictated(saved);
      if (!field.ref.current.text) field.put({ text: saved.text, spans, dictations });
      // A tentativa já o guarda: em disco também aqui, voltaria ao campo depois de enviado pela conversa.
      if (field.ref.current.text === saved.text) {
        field.forget(field.ref.current);
        holdMentionRefs(refsKey, attemptMentions(saved));
      }
      // A fala guardada volta pelo ditado, não pela tira de anexos.
      const kept = attemptAttachments(saved).filter((a) => !a.voiceId);
      if (kept.length && !slot.attachments.length) updateSlot(slot, { attachments: kept });
    }
    setRestored(true);
  }, [serverId]);

  // O que veio do Compartilhar com "Nova conversa": só a da tela inicial recolhe, depois da tentativa guardada. Com um
  // envio em andamento espera: a conversa que abre em seguida limpa o campo.
  const shared = useSharedIntake((s) => (home ? s.waiting[NEW_CONVERSATION] : undefined));
  useEffect(() => {
    if (!shared || !restored || sending) return;
    clearShared(NEW_CONVERSATION);
    if (shared.files.length) updateSlot(slot, { attachments: [...slot.attachments, ...shared.files] });
    if (shared.text) setText((current) => joinDrafts(current, shared.text));
  }, [shared, restored, sending, slot]);

  // A cópia do anexo é da tentativa enquanto ela existir; só a de ninguém pode ser apagada.
  const heldByAttempt = (uri: string) => {
    const current = useNewConversation.getState().attempts[serverId];
    return !!current && attemptAttachments(current).some((a) => a.uri === uri);
  };

  // Na tela inicial (base da pilha) a conversa empilha, e voltar chega aqui com o campo limpo;
  // na rota /create, empilhada sobre a inicial, ela toma o lugar da criação.
  const open = (name: string) => {
    const href = (`/s/${serverId}/${name}` as never) as never;
    field.forget();
    removeSentContextRefs(refsKey, contextRefsSnapshot(refsKey));
    saveNewChatTray(refsKey);
    // O erro era da fala que esta mensagem levou.
    dictation.dismissError();
    updateSlot(slot, { attachments: [], generation: slot.generation + 1 });
    if (router.canGoBack?.() ?? true) return router.replace(href);
    field.clear();
    router.push(href);
  };

  // Cria e envia em passos separados; o chat abre mesmo com input recusado ou incerto.
  const advance = async () => {
    if (submitting.current) return;
    markSubmitting(true);
    try { await advanceOnce(); } finally { markSubmitting(false); }
  };

  const advanceOnce = async () => {
    let current = useNewConversation.getState().attempts[serverId];
    if (current?.phase === 'created') {
      await sendFirstInput(serverId, current.id);
      current = useNewConversation.getState().attempts[serverId];
    }
    if (!mounted.current || !current?.sessionName) return;
    // Entregues, as cópias locais dos anexos já não servem a ninguém.
    if (current.phase === 'sent') for (const sent of attemptAttachments(current)) dropCopy(sent.uri);
    if (current.phase === 'created' || current.phase === 'sent' || current.phase === 'send_unknown') open(current.sessionName);
  };

  const recording = dictation.gravando || dictation.transcribing;
  const hasContent = !!text.trim() || attachments.length > 0 || dictation.attachments.length > 0;

  // ── Comandos: as sugestões do `/` da conversa aberta, com a lista da conta e pasta escolhidas ──
  const [caret, setCaret] = useState<{ start: number; end: number } | null>(null);
  const sel = selection ?? caret;
  const caretPos = !sel ? text.length : sel.start === sel.end ? Math.min(sel.end, text.length) : -1;
  const slashToken = useMemo(() => slashTokenAt(text, caretPos), [text, caretPos]);
  const slashQuery = commandSource ? slashToken?.query ?? null : null;
  const { commands, error: commandsError, retry: retryCommands } = useNewChatCommands(server, commandSource, slashQuery !== null);
  const suggestions = useMemo(() => slashMatches(commands ?? [], slashQuery), [commands, slashQuery]);
  const replaceText = useCallback((next: string, cursor = next.length) => {
    setText(next);
    setSelection({ start: cursor, end: cursor });
  }, [setText]);
  // Sem sessão ainda não há para onde enviar: a escolha só vira o texto do campo, e o Enviar cria a conversa com ele.
  const pickSlash = (c: CommandInfo) => {
    if (!slashToken) return;
    const next = replaceSlashToken(text, slashToken, c.name);
    replaceText(next.text, next.cursor);
  };

  // ── Menções: a lista do `@` da conversa aberta, sem os arquivos, que só se buscam numa sessão ──
  const guest = !!(forward?.at ?? server).invite;
  const picked = useContextRefsFor(refsKey);
  // A bandeja guarda a escolha inteira: passar por outra máquina e voltar não perde a conta nem a sessão.
  const refs = useMemo(() => refsSeenFrom(picked, serverId, guest), [picked, serverId, guest]);
  const readText = useCallback(() => field.ref.current.text, [field.ref]);
  const mentions = useFieldMentions({
    serverId, refsKey, text, caret: caretPos, off: !!slashToken || collapsed, readText, replaceText,
  });
  // Pelo texto de agora: na abertura, a tentativa guardada já pôs outro no campo.
  // Vai ao disco a cada texto, como ele: outra tela aberta pode ter gravado a bandeja dela.
  useEffect(() => { reconcileSessionContextRefs(refsKey, readText()); saveNewChatTray(refsKey); }, [refsKey, text, picked, readText]);

  // Escondida com a tela inicial recolhida, a caixa não deixa a lista para trás.
  const suggesting = writing && !collapsed && !dictation.gravando
    && (mentions.list.query !== null || (slashQuery !== null && (suggestions.length > 0 || !!commandsError)));

  // Tela baixa (iPhone SE, celular deitado): a faixa do meio cede antes do campo, senão o Enviar sai da área.
  // Com sugestões abertas ela não cede: é onde a lista cabe.
  const voiceShown = useVoiceOrbShown();
  const middleReserve = suggesting ? MIDDLE_RESERVE : Math.min(MIDDLE_RESERVE, Math.max(MIDDLE_MIN_RESERVE, areaHeight * 0.15));
  const measured = !!(areaHeight && blockHeight && fieldHeight);
  const fieldRoom = areaHeight - middleReserve - (blockHeight - fieldHeight);
  // Pela altura que o campo pode ter, e não pela de agora: senão a orbe trocaria de tamanho a cada linha escrita.
  const orbTight = !!home && !collapsed && measured && fieldRoom - VOICE_ORB_TALL < FIELD_MAX_HEIGHT;
  const orbReserve = home && voiceShown ? orbTight ? VOICE_ORB_COMPACT : VOICE_ORB_TALL : 0;
  const fieldMax = measured ? Math.max(FIELD_MIN_HEIGHT, Math.min(FIELD_MAX_HEIGHT, fieldRoom - orbReserve)) : FIELD_MAX_HEIGHT;

  const handleSend = async () => {
    if (!body || blocked || busy || !restored || recording || !hasContent || copying > 0 || submitting.current) return;
    markSubmitting(true);
    try {
      // A reserva é desta máquina: encaminhada, a sessão nasce fria lá.
      const ticket = forward ? null : takePrewarm?.() ?? null;
      const { text, dictated } = field.take();
      await beginAttempt(serverId, {
        body: ticket ? { ...body, prewarm: ticket.id } : body, reserveName: ticket?.name,
        text, dictated, refs: refsForMessage(contextRefsSnapshot(refsKey), text), attachments: [...attachments.map((a) => withoutUpload(a)), ...dictation.attachments],
        forward: forward ? { via: server.id, machine: forward.machine } : null,
      });
      if (!useNewConversation.getState().attempts[serverId]?.sessionName) resumePrewarm?.();
      await advanceOnce();
    } finally { markSubmitting(false); }
  };

  const discard = (id: string) => {
    const held = pending ? attemptAttachments(pending) : [];
    discardAttempt(serverId, id);
    // Sessão já criada guarda os anexos no rascunho dela; sem sessão e fora do campo, ninguém mais os usa.
    if (pending?.sessionName || useNewConversation.getState().attempts[serverId]) return;
    field.save();
    // A fala sem sessão volta a esperar no ditado: só o descarte dela apaga o áudio.
    for (const a of held) if (!a.voiceId && !attachments.some((b) => b.uri === a.uri)) dropCopy(a.uri);
  };

  const openSheet = (kind: 'folder' | 'resume', opener: View | null) => {
    sheetOpener.current = opener;
    setSheet(kind);
  };
  const closeSheet = useCallback(() => setSheet(null), []);
  const onSheetDismiss = () => {
    closeSheet();
    if (mounted.current && sheetOpener.current) AccessibilityInfo.sendAccessibilityEvent(sheetOpener.current, 'focus');
  };

  const pending = attempt && attempt.phase !== 'draft' ? attempt : null;
  const receivedMessages = issue?.kind === 'unknown' && issue.events
    ? issue.events.filter((event) => event.kind === 'user_msg').slice(-3) : null;
  const canSend = !!body && !blocked && !busy && restored && !pending && !recording && copying === 0 && hasContent;

  // Sem pasta escolhida o seletor ocupa o meio; escolhida, o meio fica com o título, como no PC.
  const showPicker = destinationPending && sheet === null;
  // Sem pasta o título fica colado à caixa, com o seletor no meio; pela pasta pendente, e não pelo
  // seletor à vista, para a pílula não mudar de lugar com o painel de pasta aberto preso a ela.
  const heroInMiddle = !destinationPending;
  // O teclado abre junto com a tela: o título fica à vista com ele, e o meio rola quando não cabe.
  const hero = (
    <Animated.View style={[styles.topPills, !home && riseTopStyle]}>{topPills((opener) => openSheet('folder', opener))}</Animated.View>
  );

  return (
    <View style={styles.root}>
      <KeyboardAvoidingView behavior="padding" automaticOffset={keyboardOffset === undefined}
                            keyboardVerticalOffset={keyboardOffset} style={styles.keyboard}>
      <View style={styles.area} onLayout={(event) => setAreaHeight(event.nativeEvent.layout.height)}>
      <ComposerViewport>
      <View style={styles.middle}>
      {home ? <Animated.View style={[styles.homeList, listStyle]} pointerEvents={collapsed ? 'auto' : 'none'}
        accessibilityElementsHidden={!collapsed} importantForAccessibility={collapsed ? 'auto' : 'no-hide-descendants'}>
        <WorkingMarkPaused.Provider value={parentPaused || !collapsed}>
          <TourHidden.Provider value={!collapsed}>{home.sessions}</TourHidden.Provider>
        </WorkingMarkPaused.Provider>
      </Animated.View> : null}
      <Animated.View style={[styles.states, home && conversationStyle]} pointerEvents={collapsed ? 'none' : 'auto'}
        accessibilityElementsHidden={collapsed} importantForAccessibility={collapsed ? 'no-hide-descendants' : 'auto'}>
      {/* Arrastar o meio para baixo fecha o teclado, como na conversa. */}
      <ScrollView style={styles.states} contentContainerStyle={styles.scroll} keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag">
        {!home && !reduced && !showPicker && !pending ? <HomeIntroMark epoch={intro.epoch} /> : null}
        {showPicker ? destination : null}
        {heroInMiddle ? (
          // Os dois vãos iguais centram o título; a marca mora no de cima e só aparece se couber.
          <View style={styles.heroArea}>
            <View style={styles.heroSpace} onLayout={(event) => setMarkRoom(event.nativeEvent.layout.height)}>
              {markRoom >= MARK_SIZE + theme.base.space[4] ? <HomeQuietMark size={MARK_SIZE} /> : null}
            </View>
            {hero}
            <View style={styles.heroSpace} />
          </View>
        ) : null}
        {notices}

        {pending ? (
          <View style={styles.pending}>
            <Text style={styles.label}>{m.nova_conversa_guardada()}</Text>
            <Text style={styles.pendingText} numberOfLines={3}>{pending.text}</Text>
            {attemptAttachments(pending).map((a) => (
              <View key={a.uri} style={styles.pendingAttach}>
                <Icon name={a.voiceId ? 'Mic' : 'Paperclip'} size={14} color={theme.tokens.text.muted} />
                <Text style={[styles.hint, styles.flex]} numberOfLines={1}>{a.voiceId ? voiceLength(a.durationMs) : a.name}</Text>
              </View>
            ))}
            {receivedMessages ? (
              <View>
                <Text style={styles.label}>{m.new_conversation_received_messages()}</Text>
                {receivedMessages.length ? receivedMessages.map((event) => (
                  <Text key={event.id} style={styles.pendingText} numberOfLines={3}>{contextRefsPlainText(event.text ?? '')}</Text>
                )) : <Text style={styles.hint}>{m.new_conversation_no_received_messages()}</Text>}
              </View>
            ) : null}
            {pending.sessionName && (pending.phase === 'created' || pending.phase === 'sent' || pending.phase === 'send_unknown') ? (
              <Pressable accessibilityRole="button" accessibilityState={{ disabled: busy, busy }} onPress={() => open(pending.sessionName!)} disabled={busy} style={[styles.secondary, busy && styles.disabled]}>
                <Text style={styles.secondaryTxt}>{m.nova_conversa_abrir()}</Text>
              </Pressable>
            ) : null}
            {pending.phase === 'created' ? (
              <Pressable accessibilityRole="button" accessibilityState={{ disabled: busy, busy }} onPress={() => void advance()} disabled={busy} style={[styles.secondary, busy && styles.disabled]}>
                <Text style={styles.secondaryTxt}>{m.nova_conversa_reenviar()}</Text>
              </Pressable>
            ) : null}
            {pending.phase === 'create_unknown' || pending.phase === 'send_unknown' ? (
              <Pressable accessibilityRole="button" accessibilityState={{ disabled: busy, busy }} onPress={() => void recoverAttempt(serverId)} disabled={busy} style={[styles.secondary, busy && styles.disabled]}>
                <Text style={styles.secondaryTxt}>{m.nova_conversa_conferir()}</Text>
              </Pressable>
            ) : null}
            {issue?.kind === 'candidate' ? (
              <>
                <Pressable accessibilityRole="button" onPress={() => open(issue.session.name)} style={styles.secondary}>
                  <Text style={styles.secondaryTxt}>{m.nova_conversa_abrir()}</Text>
                </Pressable>
                <Pressable accessibilityRole="button" onPress={() => adoptCandidate(serverId, pending.id)} style={styles.secondary}>
                  <Text style={styles.secondaryTxt}>{m.nova_conversa_adotar()}</Text>
                </Pressable>
              </>
            ) : null}
            <Pressable accessibilityRole="button" accessibilityState={{ disabled: busy }} onPress={() => discard(pending.id)} disabled={busy} style={[styles.ghost, busy && styles.disabled]}>
              <Text style={styles.ghostTxt}>{m.nova_conversa_descartar()}</Text>
            </Pressable>
          </View>
        ) : null}

        {issue ? <Text style={styles.error} accessibilityRole="alert">{issue.message}</Text> : null}
        {!body && !blocked && !pending ? <Text style={styles.hint}>{m.nova_conversa_sem_destino()}</Text> : null}
      </ScrollView>
      </Animated.View>
      </View>

      {home ? <VoiceOrbSlot tight={orbTight} /> : null}
      <Animated.View style={home ? [styles.formFrame, frameStyle] : styles.shrink}>
      {home ? <Animated.View style={[styles.launcherPosition, launcherStyle]} pointerEvents={collapsed ? 'auto' : 'none'}
        accessibilityElementsHidden={!collapsed} importantForAccessibility={collapsed ? 'auto' : 'no-hide-descendants'}
        onLayout={(event) => { launcherHeight.value = event.nativeEvent.layout.height; }}>
        <Glass variant="chrome" style={styles.launcher}>
          <View style={styles.launcherRow}>
            <Pressable ref={launcherAnchor.ref} onLayout={launcherAnchor.onLayout} collapsable={false} style={styles.launcherText}
              accessibilityRole="button" accessibilityLabel={launcherLabel} accessibilityLiveRegion="polite"
              onPress={() => { reportTourAction('new'); home.onNewConversation(!voices.length); }}>
              <Icon name="SquarePen" size={18} color={theme.tokens.text.secondary} />
              <Text style={[styles.hint, voices.length > 0 && styles.launcherVoice]} numberOfLines={1}>{launcherLabel}</Text>
            </Pressable>
            <Pressable style={styles.launcherMic} accessibilityRole="button"
              accessibilityLabel={dictation.gravando ? m.composer_parar_gravacao() : m.composer_gravar_audio()}
              accessibilityState={{ disabled: dictation.transcribing || busy, busy: dictation.transcribing }}
              disabled={dictation.transcribing || busy}
              onPress={() => { home.onNewConversation(false); if (!isDemoServer(server)) void dictation.toggle(); }}>
              {dictation.transcribing ? <ActivityIndicator size="small" />
                : <Icon name={dictation.gravando ? 'Square' : 'Mic'} size={20} color={theme.tokens.text.secondary} />}
            </Pressable>
          </View>
        </Glass>
      </Animated.View> : null}
      <Animated.View style={home ? [styles.measuredForm, formStyle] : styles.shrink} pointerEvents={collapsed ? 'none' : 'auto'}
        accessibilityElementsHidden={collapsed} importantForAccessibility={collapsed ? 'no-hide-descendants' : 'auto'}
        onLayout={home ? (event) => { formHeight.value = event.nativeEvent.layout.height; } : undefined}>
      {/* O teto da doca segura a caixa enquanto a medida do campo não chega: ela encolhe e o Enviar fica à vista. */}
      <ComposerDock onLayout={(event) => setBlockHeight(event.nativeEvent.layout.height)}>
      {!heroInMiddle ? (
        <ScrollView style={styles.dockHero} bounces={false} overScrollMode="never" keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag">{hero}</ScrollView>
      ) : null}

      <Animated.View style={[styles.shrink, !home && riseStyle]}>

      {optionNotice}
      <View ref={folderAnchor} collapsable={false} style={styles.optionPills}>{optionPills}</View>
      {/* Campo em cima, na largura toda; anexo, microfone, chip do provider e Enviar na linha de baixo. */}
      <ComposerBox focused={focused} underBox={theme.base.space[2]} above={fieldTop} popup={!suggesting ? null : <>
        <SessionMentionSuggest {...mentions.list} />
        <SlashSuggest matches={suggestions} query={slashQuery ?? ''} onPick={pickSlash}
          error={slashQuery !== null ? commandsError : ''} onRetry={retryCommands} />
      </>} footer={(
        <ComposerActions attach={{ onPress: () => setAttachMenuOpen(true), disabled: busy || dictation.gravando }}
          mic={{ onPress: () => void dictation.toggle(), disabled: dictation.transcribing || busy, busy: dictation.transcribing,
            recording: dictation.gravando, styleLabel: dictationStyle, onStyle: () => setStyleMenuOpen(true) }}
          settings={providerChip}
          beforeMic={resume ? <View ref={resumeAnchor}><HistoryButton busy={resume.busy}
            disabled={busy || resume.busy} onPress={() => openSheet('resume', resumeAnchor.current)} /></View> : null}
          send={{ label: m.nova_conversa_enviar(), disabled: !canSend, busy: busy || copying > 0, showBusy: true, onPress: () => void handleSend() }} />
      )}>
        {refs.length ? (
          <ContextRefTray refs={refs} draftKey={refsKey} disabled={busy} onRemoveSessionToken={mentions.removeSessionToken} onRemoveModel={mentions.removeModel} />
        ) : null}
        <AttachmentStrip attachments={attachments} onRemove={removeAttachment} disabled={busy} />
        {/* Até cinco linhas e rola; com o teclado aberto, só o que cabe acima dele. */}
        <View onLayout={({ nativeEvent: { layout } }) => { setFieldHeight(layout.height); setFieldTop(layout.y); }}>
        <ComposerInput ref={input} value={text} onChangeText={(value) => { setAtField(true); setText(value); }}
          onFocus={() => { setFocused(true); setAtField(true); }} onBlur={() => { setFocused(false); setAtField(false); }}
          selection={selection}
          onSelectionChange={(e) => { setSelection(undefined); setCaret(e.nativeEvent.selection); }}
          maxHeight={fieldMax} marks={field.marks}
          placeholder={m.composer_mensagem_para({ nome: providerLabel })} accessibilityLabel={m.nova_conversa_placeholder()}
          editable={!collapsed} autoFocus={!home && (router.canGoBack?.() ?? true)} recording={dictation.gravando} rms={dictation.rms} limit={dictation.limit} onCancelRecording={dictation.cancel}
          onPaste={(files, error) => {
            if (busy || dictation.gravando) return;
            paste(files, error);
          }} />
        </View>
        <FieldDictations audios={field.audios} segments={field.segments} switchable={field.switchable} playing={field.playing} onPlay={field.play} onStop={field.stop}
          removing={field.removing} onRemoving={field.setRemoving} onRemove={field.remove} removed={recording ? null : field.removed} onUndo={field.undoRemove}
          revising={field.revising} disabled={busy || collapsed || recording} onVersion={(id, version) => void field.changeVersion(id, version)} />
        <VoiceAttachments voices={voices} busy={dictation.busyText} label={dictation.silent ? m.composer_transcricao_vazia() : m.dictation_goes_as_audio()}
          disabled={busy || dictation.gravando}
          onRetry={dictation.retry} onRemove={dictation.discardPending} onUndo={dictation.undo} />
        {dictation.error ? <Text style={styles.error} accessibilityRole="alert">{dictation.error}</Text> : null}
        {field.error ? <Text style={styles.error} accessibilityRole="alert">{field.error}</Text> : null}
        {attachError ? <Text style={styles.error} accessibilityRole="alert">{attachError}</Text> : null}
      </ComposerBox>
      <View style={styles.underBox} />
      </Animated.View>
      </ComposerDock>
      </Animated.View>
      </Animated.View>
      </ComposerViewport>
      </View>
      </KeyboardAvoidingView>

      <AnchoredPanel open={sheet === 'resume'} anchor={sheetOpener.current} onClose={closeSheet} onDismissed={onSheetDismiss}
        label={m.criar_retomar()} closeLabel={m.native_close()} radius={12} padding={4}>
        <SettingsList items={resume?.entries ?? []} onPick={(id) => { closeSheet(); resume?.onPick(id); }} />
      </AnchoredPanel>

      {/* O menu de pasta do PC (render_compact_folders): painel preso à pílula, como os menus das outras pílulas. */}
      <AnchoredPanel
        open={sheet === 'folder'}
        anchor={folderAnchor.current ?? sheetOpener.current}
        maxHeightRatio={0.75}
        onClose={closeSheet}
        onDismissed={onSheetDismiss}
        label={m.native_new_chat_folder()}
        closeLabel={m.native_close()}
      >
        {sheet === 'folder' ? folderPanel(closeSheet) : null}
      </AnchoredPanel>

      <DictationStyleMenu open={styleMenuOpen} onClose={() => setStyleMenuOpen(false)} server={server} />
      <AttachSheet
        open={attachMenuOpen}
        onClose={() => setAttachMenuOpen(false)}
        onPick={pick}
        onError={setAttachError}
        onPaste={() => pasteClipboard((pasted) => setText((current) => current + pasted))}
        dictationStyle={{ label: dictationStyle, onPress: () => setStyleMenuOpen(true) }}
      />
    </View>
  );
}

// Fundo transparente: quem pinta é o Background da Screen, então Aparência (Liso, Textura, Luz,
// Imagem, Transparência) vale aqui como no chat.
// Cinco linhas do corpo (24) mais o respiro de cima e de baixo do campo.
const FIELD_MAX_HEIGHT = 24 * 5 + 16;
// Duas linhas: menos que isso o campo deixa de servir para escrever.
const FIELD_MIN_HEIGHT = 24 * 2 + 16;
// O que o meio guarda com o teclado aberto, para arrastar e fechá-lo. Acima da reserva do
// ComposerDock (96): assim a doca só aperta antes da primeira medida, e a medida nunca sai torta.
const MIDDLE_RESERVE = 120;
// Um alvo de toque: o mínimo que ainda dá para arrastar e baixar o teclado.
const MIDDLE_MIN_RESERVE = 44;
const MARK_SIZE = 84;

const styles = StyleSheet.create((theme) => ({
  root: { flex: 1, backgroundColor: 'transparent' },
  keyboard: { flex: 1 },
  area: { flex: 1 },
  shrink: { flexShrink: 1, minHeight: 0 },
  middle: { flex: 1, minHeight: 44, position: 'relative' },
  homeList: { position: 'absolute', top: 0, left: 0, right: 0, bottom: 0 },
  states: { flex: 1, minHeight: 44 },
  formFrame: { position: 'relative', overflow: 'hidden' },
  measuredForm: { position: 'absolute', left: 0, right: 0, bottom: 0 },
  launcherPosition: { position: 'absolute', left: 0, right: 0, bottom: 0 },
  launcher: { marginHorizontal: theme.base.space[2], borderRadius: theme.base.radius.xl, paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[0.5] },
  launcherRow: { flexDirection: 'row', alignItems: 'center', minHeight: 54 },
  launcherText: { flex: 1, minWidth: 0, minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  launcherMic: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  scroll: { flexGrow: 1, padding: theme.base.space[4], gap: theme.base.space[4] },
  heroArea: { flexGrow: 1 },
  // Na doca, sem espaço, o título rola e encolhe muito antes da caixa: o Enviar fica à vista com o teclado.
  dockHero: { flexGrow: 0, flexShrink: 1000, minHeight: 0 },
  heroSpace: { flexGrow: 1, flexBasis: 0, position: 'relative' },
  // O título da conversa nova, no meio da área livre (ou colado à caixa enquanto falta a pasta).
  topPills: {
    alignItems: 'center',
    gap: theme.base.space[1],
    paddingHorizontal: theme.base.space[4],
    paddingTop: theme.base.space[4],
    paddingBottom: theme.base.space[3],
  },
  // 34 pt + hitSlop 5 = 44 pt de toque; o ícone fica sem fundo, como no PC.
  tool: { width: 34, height: 34, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  dim: { opacity: 0.5 },
  // Onde trabalha, conta e terminal numa linha só, acima da caixa; a conta encolhe com "…".
  optionPills: {
    flexDirection: 'row',
    alignItems: 'center',
    // Respiro entre as pílulas e até a caixa: alvos pequenos colados levam o dedo ao vizinho.
    gap: theme.base.space[3],
    paddingHorizontal: theme.base.space[3],
    paddingBottom: theme.base.space[3],
    minHeight: 34,
  },
  underBox: { height: theme.base.space[2] },
  flex: { flex: 1 },
  pending: {
    padding: theme.base.space[3],
    gap: theme.base.space[2],
    borderWidth: 1,
    borderColor: theme.tokens.border.subtle,
    borderRadius: theme.base.radius.md,
    backgroundColor: superficie(theme),
  },
  pendingText: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  pendingAttach: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  label: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary, fontWeight: theme.base.weight.medium },
  hint: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  launcherVoice: { color: theme.tokens.text.primary },
  error: { color: theme.tokens.status.error, fontSize: theme.base.text.sm },
  secondary: { minHeight: 44, padding: theme.base.space[2], borderWidth: 1, borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.md, justifyContent: 'center', alignItems: 'center' },
  secondaryTxt: { color: theme.tokens.text.primary, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  ghost: { minHeight: 44, padding: theme.base.space[2], justifyContent: 'center', alignItems: 'center' },
  ghostTxt: { color: theme.tokens.text.secondary, fontSize: theme.base.text.sm },
  disabled: { opacity: 0.5 },
}));
