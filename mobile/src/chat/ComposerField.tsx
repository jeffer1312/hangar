import { createContext, forwardRef, useCallback, useContext, useLayoutEffect, useMemo, useState, type ComponentProps, type ReactNode } from 'react';
import { ActionSheetIOS, ActivityIndicator, Platform, Pressable, ScrollView, StyleSheet as NativeStyleSheet, Text, View, useWindowDimensions, type LayoutChangeEvent, type TextInput, type TextStyle, type ViewProps } from 'react-native';
import { MenuView, type NativeActionEvent } from '@react-native-menu/menu';
import * as Haptics from 'expo-haptics';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { SharedValue } from 'react-native-reanimated';
import { hexParaRgb } from '@hangar/core';
import { Glass } from '../ui/Glass';
import { MultilineInput } from '../ui/MultilineInput';
import { RecordingWave } from '../ui/RecordingWave';
import { Icon } from '../ui/Icon';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../ui/haptics';
import type { DictationLimit } from '../features/ditado/useDitado';
import { useTourAnchor } from '../features/tour/TourAnchor';
import { reportTourAction } from '../features/tour/anchors';
import { deliveryModeLabel, deliveryOptions, type DeliveryControls, type DeliveryMode } from './queueDelivery';

const ComposerSpace = createContext<number | null>(null);

type Popup = { node: ReactNode; bottom: number; overlap: number };
const PopupHost = createContext<((popup: Popup | null) => void) | null>(null);
const POPUP_GAP = 6;
const POPUP_MIN_HEIGHT = 200;
// O título e uma linha: com texto longo numa tela baixa, o campo rola antes para a lista caber.
const POPUP_ROOM = 104;

// A lista de sugestões é desenhada aqui, e não na caixa: o vidro recorta o que sai dele, e o Android não rola uma lista
// que passa dos limites de quem a contém. `above` fica fora da área medida, mas a lista pode cobri-lo.
export function ComposerViewport({ above, children }: { above?: ReactNode; children: ReactNode }) {
  const [height, setHeight] = useState<number | null>(null);
  const [frameHeight, setFrameHeight] = useState(0);
  const [popup, setPopup] = useState<Popup | null>(null);
  const measure = useCallback((e: LayoutChangeEvent) => setHeight(e.nativeEvent.layout.height), []);
  return <View style={styles.viewport} onLayout={(e) => setFrameHeight(e.nativeEvent.layout.height)}>
    {above}
    <View style={styles.viewport} testID="composer-viewport" onLayout={measure}>
      <PopupHost.Provider value={setPopup}>
        <ComposerSpace.Provider value={height}>{children}</ComposerSpace.Provider>
      </PopupHost.Provider>
    </View>
    {popup ? <View testID="composer-popup" pointerEvents="box-none" style={[styles.popupLayer, { bottom: popupBottom(popup, frameHeight) }]}>{popup.node}</View> : null}
  </View>;
}

/** Sem espaço acima da caixa, a lista desce sobre os anexos (`overlap`), nunca sobre o texto. */
export const popupBottom = ({ bottom, overlap }: Pick<Popup, 'bottom' | 'overlap'>, frameHeight: number) =>
  Math.max(bottom - overlap, Math.min(bottom, frameHeight - POPUP_GAP - POPUP_MIN_HEIGHT));

const TOUCH_TARGET = 44;
// Um anexo, três linhas e os botões: com pouco espaço, a faixa da conversa cede até sobrar um alvo de toque.
const DOCK_COMFORT = 212;
// Um aviso acima da caixa: até aqui quem cede é a conversa; daí em diante os avisos rolam.
const NOTICES_COMFORT = 72;
// Um alvo de toque na parte de cima da caixa, duas linhas de texto e os botões.
const BOX_ROOM = 176;
// Uma linha de texto e os botões: abaixo disso nem o aviso tira espaço da caixa.
const BOX_MIN = 112;
const dockCap = (available: number, notices = 0) =>
  Math.max(96, available - 96, Math.min(available - TOUCH_TARGET, DOCK_COMFORT + Math.min(notices, NOTICES_COMFORT)));

/** O que os avisos podem ocupar e o que sobra da doca para a caixa. */
export function dockRoom(available: number, noticesHeight: number, hasBox = true) {
  const most = dockCap(available, NOTICES_COMFORT);
  // Numa área baixa sobra ao menos um alvo de toque que rola: sem ele o aviso sumiria.
  const noticesMax = hasBox ? Math.max(0, most - BOX_ROOM, Math.min(TOUCH_TARGET, most - BOX_MIN)) : most - TOUCH_TARGET;
  const cap = dockCap(available, noticesHeight);
  return { cap, noticesMax, box: cap - Math.min(noticesHeight, noticesMax) };
}

const BoxRoom = createContext<number | null>(null);

/** `notices`: avisos e pedidos acima da caixa. A altura deles sai da conta da caixa; sem isso ela transborda a doca. */
export function ComposerDock({ style, notices, hasBox, children, ...props }: ViewProps & { notices?: ReactNode; hasBox?: boolean }) {
  const availableHeight = useContext(ComposerSpace);
  const { height } = useWindowDimensions();
  const [noticesHeight, setNoticesHeight] = useState(0);
  // Fila e anexos também crescem: o teto do campo sozinho não preserva a conversa.
  const room = dockRoom(availableHeight ?? height, notices ? noticesHeight : 0, hasBox);
  return <View {...props} testID="chat-dock" style={[style, { maxHeight: room.cap, flexShrink: 1 }]}>
    {notices ? <ScrollView testID="composer-notices" style={[styles.notices, { maxHeight: room.noticesMax }]} alwaysBounceVertical={false}
      keyboardShouldPersistTaps="handled" nestedScrollEnabled onContentSizeChange={(_w, h) => setNoticesHeight(h)}>{notices}</ScrollView> : null}
    <BoxRoom.Provider value={room.box}>{children}</BoxRoom.Provider>
  </View>;
}

// Cabe um anexo inteiro: o trecho com conteúdo nunca encolhe abaixo disso; quem cede é o campo, que rola por dentro.
const SECTION_MIN_HEIGHT = 96;
const FIELD_MIN_HEIGHT = 40;
// Cabeçalho, onda e linha do limite; no último minuto entra a linha do aviso.
const RECORDING_MIN_HEIGHT = 104;
const LAST_MINUTE_HEIGHT = 48;
const recordingHeight = (lastMinute: boolean) => RECORDING_MIN_HEIGHT + (lastMinute ? LAST_MINUTE_HEIGHT : 0);

// `footer`: os botões ficam fora da rolagem, sempre à vista no pé da caixa, por mais que o texto cresça.
// `field` também fica fora: com a caixa espremida ele encolhe e rola por dentro até o cursor, em vez de
// sair do recorte; o que vem acima (`children`) e abaixo (`below`) dele rola no próprio trecho.
export function ComposerBox({ focused, children, field, below, footer, popup, underBox = 0, above = 0, recording = false, lastMinute = false, roomy = false }: {
  roomy?: boolean;
  /** Sugestões soltas acima da caixa; fora de um `ComposerViewport` (miniaturas), entram no fluxo. */
  popup?: ReactNode;
  /** Espaço entre a caixa e o pé do `ComposerViewport`. */
  underBox?: number;
  /** Sem `field`: onde o campo começa dentro da caixa, para a lista poder cobrir o que vem antes dele. */
  above?: number;
  focused: boolean; children?: ReactNode; field?: ReactNode; below?: ReactNode; footer?: ReactNode; recording?: boolean;
  /** Último minuto do ditado: a faixa de gravação ganha uma linha. */
  lastMinute?: boolean;
}) {
  const { theme } = useUnistyles();
  const accent = hexParaRgb(theme.tokens.accent.base);
  const [aboveHeight, setAboveHeight] = useState(0);
  // Numa tela baixa (deitado, com teclado) o mínimo cede, senão empurra os botões para fora da caixa.
  const availableHeight = useContext(ComposerSpace);
  const { height } = useWindowDimensions();
  const available = availableHeight ?? height;
  const boxRoom = useContext(BoxRoom) ?? dockCap(available);
  const sectionMin = Math.min(SECTION_MIN_HEIGHT, (availableHeight ?? Infinity) / 4);
  const [belowHeight, setBelowHeight] = useState(0);
  const [footerHeight, setFooterHeight] = useState(0);
  const [boxHeight, setBoxHeight] = useState(0);
  const [sectionHeight, setSectionHeight] = useState(0);
  const [scrolled, setScrolled] = useState(0);
  const overlap = field === undefined ? Math.max(0, above - theme.base.space[3] - scrolled) : sectionHeight;
  const host = useContext(PopupHost);
  const measureBox = (e: LayoutChangeEvent) => setBoxHeight(e.nativeEvent.layout.height);
  useLayoutEffect(() => {
    host?.(popup ? { node: popup, bottom: boxHeight + underBox + POPUP_GAP, overlap } : null);
  }, [host, popup, boxHeight, underBox, overlap]);
  useLayoutEffect(() => () => host?.(null), [host]);
  const inline = host || !popup ? null : <View style={styles.popupInline}>{popup}</View>;
  const border = focused && accent ? { borderColor: `rgba(${accent.join(',')},0.45)` } : null;
  if (field !== undefined) {
    // Sem piso o Yoga espreme a caixa e o recorte do vidro come o Enviar; com ele, quem cede altura são os mods.
    // O piso cabe no teto da doca: o que falta sai dos trechos de cima e de baixo, nunca do campo nem dos botões.
    const gap = theme.base.space[1];
    const fieldMin = recording ? recordingHeight(lastMinute) : FIELD_MIN_HEIGHT;
    const fixed = theme.base.space[3] + (aboveHeight > 0 ? gap : 0) + fieldMin + (belowHeight > 0 ? gap : 0) + footerHeight + 2;
    const wanted = Math.min(aboveHeight, sectionMin) + Math.min(belowHeight, sectionMin);
    const room = Math.max(0, boxRoom - fixed);
    // Apertada, a caixa guarda a segunda linha do texto antes de abrir os trechos além de um alvo de toque.
    const sections = Math.max(Math.min(room, TOUCH_TARGET), room - (recording ? 0 : theme.type.body.lineHeight));
    const scale = wanted > sections ? sections / wanted : 1;
    const aboveMin = Math.min(aboveHeight, sectionMin) * scale;
    const belowMin = Math.min(belowHeight, sectionMin) * scale;
    const minHeight = fixed + aboveMin + belowMin;
    // O Yoga divide o aperto pelo tamanho de cada um: sem este peso o trecho de cima fica com a segunda linha do campo.
    const squeezed = scale < 1 && styles.squeezed;
    // O Yoga não encolhe o campo quando o trecho de cima já está no piso: sem este teto, texto longo com anexo cobre os botões.
    const boxMax = popup ? Math.min(boxRoom, available - POPUP_ROOM - 2 * POPUP_GAP - underBox) : boxRoom;
    const fieldMax = Math.max(fieldMin, boxMax - minHeight + fieldMin);
    return <>{inline}<Glass variant="chrome" onLayout={measureBox} style={[styles.box, styles.splitBox, roomy && styles.alignedBox, { minHeight }, border]}>
      <ScrollView testID="composer-above" onLayout={(e) => setSectionHeight(e.nativeEvent.layout.height)} style={[styles.boxScroll, squeezed, { minHeight: aboveMin }]} contentContainerStyle={styles.section}
        keyboardShouldPersistTaps="handled" nestedScrollEnabled onContentSizeChange={(_w, h) => setAboveHeight(h)}>
        {children}
      </ScrollView>
      {aboveHeight > 0 ? <View style={styles.sectionGap} /> : null}
      <View testID="composer-field" style={[styles.fieldSlot, roomy && styles.alignedField, { minHeight: fieldMin, maxHeight: fieldMax }]}>{field}</View>
      {belowHeight > 0 ? <View style={styles.sectionGap} /> : null}
      <ScrollView testID="composer-below" style={[styles.boxScroll, squeezed, { minHeight: belowMin }]} contentContainerStyle={styles.section}
        keyboardShouldPersistTaps="handled" nestedScrollEnabled onContentSizeChange={(_w, h) => setBelowHeight(h)}>
        {below}
      </ScrollView>
      {footer ? <View style={[styles.splitFooter, roomy && styles.alignedFooter]} onLayout={(e) => setFooterHeight(e.nativeEvent.layout.height)}>{footer}</View> : null}
    </Glass></>;
  }
  return <>{inline}<Glass variant="chrome" onLayout={measureBox} style={[styles.box, border]}>
    <ScrollView style={styles.boxScroll} scrollEventThrottle={32} onScroll={(e) => setScrolled(e.nativeEvent.contentOffset.y)} contentContainerStyle={footer ? styles.boxContentAbove : styles.boxContent} keyboardShouldPersistTaps="handled" nestedScrollEnabled>
      {children}
    </ScrollView>
    {footer ? <View style={styles.boxFooter}>{footer}</View> : null}
  </Glass></>;
}

/** Um pedaço do campo e a marca dele; os pedaços juntos são o texto inteiro. */
export type FieldMark = { text: string; style?: TextStyle };

export const ComposerInput = forwardRef<TextInput, ComponentProps<typeof MultilineInput> & {
  recording: boolean; rms: SharedValue<number>; onCancelRecording: () => void;
  limit?: DictationLimit | null;
  /** Realça trechos do próprio campo, que continua editável. */
  marks?: FieldMark[] | null;
}>(function ComposerInput({ recording, rms, onCancelRecording, limit, marks, ...props }, ref) {
  const { theme } = useUnistyles();
  const { height } = useWindowDimensions();
  const availableHeight = useContext(ComposerSpace);
  const maxHeight = Math.max(40, Math.min(props.maxHeight ?? height * 0.4, availableHeight === null ? Infinity : availableHeight * 0.6));
  const { fontFamily, fontSize, lineHeight, fontWeight, fontStyle, fontVariant, letterSpacing } = NativeStyleSheet.flatten<TextStyle>([
    styles.inputText, props.mono && { fontFamily: theme.base.fontMono }, props.style,
  ]);
  const [textHeight, setTextHeight] = useState(40);
  const measureText = useCallback((e: LayoutChangeEvent) => setTextHeight(Math.ceil(e.nativeEvent.layout.height)), []);
  return <View style={[styles.inputWrap, recording && { minHeight: recordingHeight(!!limit?.lastMinute) }]}>
    {/* O tamanho do input pode não mudar ao receber ditado; a medida precisa independer dele. */}
    <Text style={[styles.inputText, { fontFamily, fontSize, lineHeight, fontWeight, fontStyle, fontVariant, letterSpacing }, styles.measureText]} onLayout={measureText} pointerEvents="none"
      accessible={false} accessibilityElementsHidden importantForAccessibility="no-hide-descendants"
      allowFontScaling={props.allowFontScaling} maxFontSizeMultiplier={props.maxFontSizeMultiplier}>
      {`${props.value ?? ''}\u200b`}
    </Text>
    {/* O TextInput aceita o texto como filhos no lugar do `value`: mesmo campo, sem desmontar nem perder foco ou cursor. */}
    <MultilineInput {...props} {...(marks ? { value: undefined, children: marks.map((mark, i) => <Text key={i} style={mark.style}>{mark.text}</Text>) } : {})} ref={ref} maxHeight={maxHeight} measuredHeight={textHeight}
      style={[styles.inputText, styles.shrinkInput, props.style, recording && styles.hidden]} editable={!recording && props.editable !== false}
      accessibilityElementsHidden={recording} importantForAccessibility={recording ? 'no-hide-descendants' : 'auto'} />
    {recording ? <View style={styles.wave}><RecordingWave rms={rms} onCancel={onCancelRecording} limit={limit} /></View> : null}
  </View>;
});

type Action = { onPress: () => void; disabled: boolean; busy?: boolean; showBusy?: boolean };
type ModeMenu = { delivery: DeliveryControls; onPick: (mode: DeliveryMode) => void };

// Toque longo no Enviar escolhe o modo de envio: com a fila vazia não há painel, e este é o caminho de volta.
// iOS usa a folha de ações (o menu de contexto engolia o toque simples), Android o PopupMenu.
export function modeMenuHandlers(menu: ModeMenu | undefined) {
  if (!menu) return null;
  const options = deliveryOptions(menu.delivery);
  const pick = (mode: string) => {
    const option = options.find((o) => o.mode === mode);
    if (!option || option.disabled || menu.delivery.mode === option.mode) return;
    haptic.selection();
    menu.onPick(option.mode);
  };
  const openIOS = () => {
    void Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Medium).catch(() => {});
    const enabled = options.filter((o) => !o.disabled);
    const current = options.find((o) => o.checked)!;
    const jev = options.find((o) => o.mode === 'jev');
    ActionSheetIOS.showActionSheetWithOptions({
      title: m.mobile_queue_mode_label(),
      message: [m.mobile_queue_mode_current({ mode: deliveryModeLabel(current.mode) }), jev?.disabled ? menu.delivery.help : ''].filter(Boolean).join('\n'),
      options: [...enabled.map((o) => deliveryModeLabel(o.mode)), m.comum_cancelar()],
      cancelButtonIndex: enabled.length,
    }, (i) => { if (i < enabled.length) pick(enabled[i].mode); });
  };
  // O PopupMenu do Android não marca opção (state e subtitle são só iOS): a atual vem dita no título.
  const actions = options.map((o) => ({ id: o.mode, attributes: { disabled: o.disabled },
    title: o.checked ? m.mobile_queue_mode_selected({ mode: deliveryModeLabel(o.mode) }) : deliveryModeLabel(o.mode) }));
  // O toque longo não chega pelo leitor de tela no Android: cada modo vira uma ação do botão.
  const a11yActions = options.filter((o) => !o.disabled).map((o) => ({ name: o.mode, label: deliveryModeLabel(o.mode) }));
  return { pick, openIOS, actions, a11yActions, current: options.find((o) => o.checked)!.mode };
}

export function ComposerActions({ attach, mic, send, settings, beforeMic, afterMic, afterSettings, modeMenu, tour = false, roomy = false }: {
  roomy?: boolean;
  attach: Action;
  mic: Action & { recording: boolean; styleLabel: string; onStyle: () => void };
  send: Action & { label: string; hint?: string; editing?: boolean; count?: number; visible?: boolean };
  settings: ReactNode; beforeMic?: ReactNode; afterMic?: ReactNode; afterSettings?: ReactNode; modeMenu?: ModeMenu;
  /** Só o compositor da conversa: as miniaturas das novidades usam as mesmas peças sem registrar no tour. */
  tour?: boolean;
}) {
  const { theme } = useUnistyles();
  const attachAnchor = useTourAnchor(tour ? 'composer-attach' : null);
  const micAnchor = useTourAnchor(tour ? 'composer-mic' : null);
  const count = send.count ?? 0;
  const menu = useMemo(() => modeMenuHandlers(modeMenu), [modeMenu]);
  const ios = Platform.OS === 'ios';
  return <View style={styles.row}>
    <Pressable ref={attachAnchor.ref} onLayout={attachAnchor.onLayout} collapsable={false}
      onPress={tour ? () => { reportTourAction('attach'); attach.onPress(); } : attach.onPress} disabled={attach.disabled} hitSlop={5}
      accessibilityState={{ disabled: attach.disabled, busy: attach.busy }}
      style={({ pressed }) => [styles.iconBtn, roomy && styles.attachGap, pressed && styles.pressed, attach.disabled && styles.disabled]}
      accessibilityLabel={m.composer_adicionar_ao_chat()} accessibilityRole="button">
      {attach.busy ? <ActivityIndicator size="small" color={theme.tokens.text.secondary} /> : <Icon name="Plus" size={22} color={theme.tokens.text.secondary} />}
    </Pressable>
    {beforeMic}
    <Pressable ref={micAnchor.ref} onLayout={micAnchor.onLayout} collapsable={false}
      onPress={tour ? () => { reportTourAction('dictation'); mic.onPress(); } : mic.onPress} disabled={mic.disabled} hitSlop={5}
      accessibilityState={{ disabled: mic.disabled, busy: mic.busy }}
      style={({ pressed }) => [styles.iconBtn, mic.recording && styles.recordingBtn, pressed && styles.pressed, mic.disabled && styles.disabled]}
      accessibilityLabel={mic.recording ? m.composer_parar_gravacao() : m.composer_gravar_audio()} accessibilityRole="button"
      onLongPress={mic.recording ? undefined : mic.onStyle}
      accessibilityHint={m.composer_mic_style_hint({ estilo: mic.styleLabel })}
      accessibilityActions={mic.recording ? undefined : [{ name: 'longpress', label: m.ditado_estilo_titulo() }]}
      onAccessibilityAction={(e) => { if (e.nativeEvent.actionName === 'longpress' && !mic.recording) mic.onStyle(); }}>
      {mic.busy && mic.showBusy ? <ActivityIndicator size="small" color={theme.tokens.text.secondary} />
        : <Icon name={mic.recording ? 'Square' : 'Mic'} size={mic.recording ? 16 : 20} color={mic.recording ? theme.tokens.status.error : theme.tokens.text.secondary} />}
    </Pressable>
    {afterMic}
    <View style={styles.spacer} />
    {settings}
    {afterSettings}
    {send.visible === false ? null : withModeMenu(menu, ios, send.disabled, <Pressable
      onPress={() => { void Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light); send.onPress(); }}
      disabled={send.disabled} hitSlop={5} accessibilityState={{ disabled: send.disabled, busy: send.busy }}
      // No Android o toque longo é do MenuView; o no-op impede que soltar o dedo vire envio.
      onLongPress={!menu ? undefined : ios ? menu.openIOS : () => {}} delayLongPress={350}
      accessibilityActions={menu?.a11yActions}
      onAccessibilityAction={(e) => menu?.pick(e.nativeEvent.actionName)}
      style={({ pressed }) => [styles.roundBtn, { backgroundColor: !send.disabled ? theme.tokens.text.primary : theme.tokens.border.default }, pressed && !send.disabled && styles.sendPressed]}
      accessibilityLabel={send.label} accessibilityHint={send.hint} accessibilityRole="button">
      {send.busy && send.showBusy ? <ActivityIndicator size="small" color={!send.disabled ? theme.tokens.bg.base : theme.tokens.text.muted} />
        : <Icon name={send.editing ? 'Check' : 'ArrowUp'} size={18} color={!send.disabled ? theme.tokens.bg.base : theme.tokens.text.muted} />}
      {count > 0 ? <View style={[styles.queueBadge, { backgroundColor: theme.tokens.status.warning }]} pointerEvents="none">
        <Text style={[styles.queueBadgeText, { color: theme.tokens.text.inverse }]} maxFontSizeMultiplier={1.4}>{count > 9 ? '9+' : count}</Text>
      </View> : null}
    </Pressable>)}
  </View>;
}

const SEND_SLOP = 5;
function withModeMenu(menu: ReturnType<typeof modeMenuHandlers>, ios: boolean, sendDisabled: boolean, button: ReactNode) {
  if (!menu) return button;
  // Enviar desativado (campo vazio) não pega o toque; o de fora recebe o toque longo e o menu abre igual.
  // O invólucro tem o tamanho do alvo (34 + 5 de cada lado): no Android o filho não recebe toque fora dele.
  const touch = ios ? <Pressable onLongPress={menu.openIOS} delayLongPress={350} accessible={false} style={styles.sendTouch}>{button}</Pressable>
    : <MenuView shouldOpenOnLongPress title={m.mobile_queue_mode_label()} actions={menu.actions} style={styles.sendTouch}
      onPressAction={({ nativeEvent }: NativeActionEvent) => menu.pick(nativeEvent.event)}>{button}</MenuView>;
  // Botão desativado não executa ação do leitor de tela: com ele assim, o modo vira o elemento, com as mesmas ações.
  return <View style={styles.sendTarget} accessible={sendDisabled} accessibilityLabel={sendDisabled ? m.mobile_queue_mode_label() : undefined}
    accessibilityValue={sendDisabled ? { text: deliveryModeLabel(menu.current) } : undefined}
    accessibilityActions={sendDisabled ? menu.a11yActions : undefined}
    onAccessibilityAction={sendDisabled ? (e) => menu.pick(e.nativeEvent.actionName) : undefined}>{touch}</View>;
}

const styles = StyleSheet.create((theme) => ({
  viewport: { flex: 1, minHeight: 0 },
  popupLayer: { position: 'absolute', top: POPUP_GAP, left: theme.base.space[2], right: theme.base.space[2], justifyContent: 'flex-end' },
  popupInline: { marginHorizontal: theme.base.space[2], marginBottom: POPUP_GAP },
  notices: { flexGrow: 0, flexShrink: 0 },
  box: { flexShrink: 1, marginHorizontal: theme.base.space[2], borderRadius: theme.base.radius.xl },
  boxScroll: { flexGrow: 0, flexShrink: 1 },
  squeezed: { flexShrink: 100 },
  // Fila, anexos e áudio também precisam ficar alcançáveis quando juntos excedem a área útil.
  boxContent: { paddingHorizontal: theme.base.space[3], paddingTop: theme.base.space[3], paddingBottom: theme.base.space[2], gap: theme.base.space[1] },
  boxContentAbove: { paddingHorizontal: theme.base.space[3], paddingTop: theme.base.space[3], gap: theme.base.space[1] },
  boxFooter: { paddingHorizontal: theme.base.space[3], paddingTop: theme.base.space[1], paddingBottom: theme.base.space[2] },
  splitBox: { paddingHorizontal: theme.base.space[3], paddingTop: theme.base.space[3] },
  // A borda acompanha a conversa. O texto e o botão de anexo mantêm o recuo que já tinham.
  alignedBox: { marginHorizontal: theme.base.space[4] },
  alignedField: { marginHorizontal: -theme.base.space[2] },
  alignedFooter: { marginLeft: -theme.base.space[2], paddingTop: theme.base.space[2] },
  attachGap: { marginRight: theme.base.space[1] },
  section: { gap: theme.base.space[1] },
  fieldSlot: { flexShrink: 1 },
  sectionGap: { height: theme.base.space[1] },
  splitFooter: { paddingTop: theme.base.space[1], paddingBottom: theme.base.space[2] },
  inputWrap: { flexShrink: 1, minHeight: FIELD_MIN_HEIGHT, justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
  inputText: { ...theme.type.body, paddingVertical: theme.base.space[2], paddingHorizontal: theme.base.space[2] },
  shrinkInput: { flexShrink: 1 },
  measureText: { position: 'absolute', top: 0, left: theme.base.space[1], right: theme.base.space[1], opacity: 0 },
  // Montado e sem altura: com display none o Fabric desmonta o campo nativo e ele perde o foco.
  hidden: { height: 0, paddingVertical: 0, opacity: 0 },
  wave: { justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  spacer: { flex: 1, minWidth: 0 },
  iconBtn: { width: 34, height: 34, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  recordingBtn: { width: 44, height: 44 },
  pressed: { backgroundColor: theme.tokens.bg.hover },
  disabled: { opacity: 0.5 },
  roundBtn: { width: 34, height: 34, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  queueBadge: { position: 'absolute', top: 0, right: 0, minWidth: 15, height: 15, paddingHorizontal: theme.base.space[0.5], borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  queueBadgeText: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.bold, lineHeight: 13 },
  sendPressed: { opacity: 0.8 },
  sendTouch: { padding: SEND_SLOP },
  // Recua o alvo para o botão ocupar os 34 de sempre; à esquerda o vão até o vizinho passa a 10, 5 para cada alvo.
  sendTarget: { marginVertical: -SEND_SLOP, marginRight: -SEND_SLOP, marginLeft: SEND_SLOP - theme.base.space[1.5] },
}));
