import { useRef, useState, type ReactNode } from 'react';
import { Modal, Platform, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  addAssistantCharacter, ASSISTANT_DRAWING_DESCRIPTION_MAX, drawAssistantDescription, drawAssistantPhoto, dropAssistantDrawing, errorText,
  type AssistantDrawing, type AssistantImageUpload, type AssistantLook, type Server,
} from '@hangar/core';
import { diskUpload } from '../../net/uploadFromDisk';
import { superficie } from '../../theme/superficie';
import { pickCamera, pickImage, type PickedAttachment } from '../../ui/attachmentPicker';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { DrawingImage } from './AssistantCharacter';
import { Button, Reveal, Spinner, Tap, usePalette } from './AssistantPageParts';
import { LookNotice } from './BoardParts';
import type { CreatorStep, DrawingState } from './drawing';
import { wearDrawing, wearOwnCharacter } from './look';
import { useLookPalette } from './lookPalette';
import * as m from '@hangar/core/src/paraglide/messages';

const NO_CODEX = 'look_drawing_no_codex';

/** "Criar o meu personagem", por cima da folha Aparência. `text`: a descrição ainda não enviada, de quem fica mais tempo na tela. `onAccounts`: as
 * contas da máquina do Assistente. */
export function CharacterCreator({ server, look, open, state, text, onText, onClose, onAccounts }: {
  server: Server; look: AssistantLook; open: boolean; state: DrawingState; text: string; onText: (text: string) => void; onClose: () => void; onAccounts: () => void;
}) {
  const p = usePalette();
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const { drawing, step, error, readError, busy, read, ask } = state;
  const [sending, setSending] = useState(false);
  const leaving = useRef(false);
  const last = useRef<ReactNode>(null);

  const close = () => { state.closed(); onClose(); };
  const go = (next: CreatorStep) => { haptic.selection(); state.go(next); };
  // O iOS não fecha a folha com este cartão ainda saindo por cima dela.
  const openAccounts = () => { close(); if (Platform.OS === 'ios') leaving.current = true; else onAccounts(); };
  /** Escolhe a imagem e a entrega a `send`. Cancelar a escolha não muda nada. */
  const withImage = async (pick: () => Promise<PickedAttachment | null>, send: (image: AssistantImageUpload) => Promise<AssistantDrawing | null>, starts = false) => {
    haptic.selection();
    await ask(async () => {
      const picked = await pick();
      if (!picked) return null;
      setSending(true);
      return send(await diskUpload(picked));
    }, starts);
    setSending(false);
  };
  const sendImage = () => void withImage(() => pickImage(true), async (image) => {
    const { file } = await addAssistantCharacter(server, image);
    wearOwnCharacter(server, file);
    onClose();
    return null;
  });
  const drawPhoto = (pick: () => Promise<PickedAttachment | null>) => () => void withImage(pick, (image) => drawAssistantPhoto(server, image), true);
  const describe = (description: string) => { haptic.selection(); void ask(() => drawAssistantDescription(server, description), true); };
  const drop = (id: string | null) => () => { haptic.selection(); void ask(() => dropAssistantDrawing(server, id ?? '')); };
  const wear = (current: AssistantDrawing, id: string) => {
    haptic.selection();
    void ask(async () => { await wearDrawing(server, id); onClose(); return { ...current, state: 'idle', id: null }; });
  };
  // Sem conta do Codex o pedido só falharia.
  const withCodex = (then: () => void) => () => { if (drawing?.available === false) go('codex'); else then(); };

  const connect = <Button label={m.assistant_create_connect_codex()} onPress={openAccounts} />;
  const problem = (reason: string, code?: unknown) => <View style={styles.problem}>
    <Text selectable accessibilityRole="alert" style={[styles.text, { color: p.danger }]}>{reason}</Text>
    {code === NO_CODEX ? connect : null}
  </View>;
  const failure = error ? problem(error.text, error.code) : null;
  const back = <Button kind="ghost" label={m.comum_voltar()} disabled={busy} onPress={() => go(null)} />;
  const working = (title: string, hint?: string) => <View style={styles.working} accessibilityLiveRegion="polite">
    <Spinner size={28} />
    <Text style={[styles.name, { color: p.ink }]}>{title}</Text>
    {hint ? <Text style={[styles.text, styles.middle, { color: p.sub }]}>{hint}</Text> : null}
  </View>;
  const again = (current: AssistantDrawing) => {
    const { source, description } = current;
    return source === 'photo' ? <Button label={m.assistant_create_pick_other()} disabled={busy} onPress={withCodex(() => go('photo'))} />
      : <Button label={m.assistant_create_again()} disabled={busy} onPress={withCodex(() => { if (description) describe(description); else go('describe'); })} />;
  };

  const view = (): { key: string; body: ReactNode } => {
    if (sending) return { key: 'sending', body: working(m.assistant_create_sending()) };
    if (step === 'photo') return { key: step, body: <>
      <Text style={[styles.text, { color: p.sub }]}>{m.assistant_create_photo_notice()}</Text>
      {failure}
      <View style={styles.actions}>
        <Button kind="primary" label={m.assistant_create_take_photo()} disabled={busy} onPress={drawPhoto(() => pickCamera(true))} />
        <Button label={m.assistant_create_pick_photo()} disabled={busy} onPress={drawPhoto(() => pickImage())} />
        {back}
      </View>
    </> };
    if (step === 'codex') return { key: step, body: <>
      <Text style={[styles.text, { color: p.sub }]} accessibilityLiveRegion="polite">{m.assistant_create_no_codex()}</Text>
      <View style={styles.actions}>{connect}{back}</View>
    </> };
    if (step === 'describe') return { key: step, body: <>
      <Text style={[styles.name, { color: p.ink }]}>{m.assistant_create_describe_field()}</Text>
      <TextInput value={text} onChangeText={onText} multiline autoFocus maxLength={ASSISTANT_DRAWING_DESCRIPTION_MAX} textAlignVertical="top"
        placeholder={m.assistant_create_describe_placeholder()} placeholderTextColor={p.ter} accessibilityLabel={m.assistant_create_describe_field()}
        style={[styles.input, { color: p.ink, backgroundColor: p.canvas, borderColor: p.line2 }]} />
      <Text style={[styles.text, { color: p.sub }]}>{m.assistant_create_describe_notice()}</Text>
      {failure}
      <View style={styles.actions}>
        <Button kind="primary" label={m.assistant_create_draw()} busy={busy} disabled={!text.trim()} onPress={() => describe(text.trim())} />
        {back}
      </View>
    </> };
    if (drawing?.state === 'drawing') return { key: 'drawing', body: <>
      {working(m.assistant_create_drawing(), m.assistant_create_drawing_hint())}
      {failure}
      <View style={[styles.actions, styles.centered]}>
        <Button kind="ghost" label={m.comum_cancelar()} busy={busy} onPress={drop(drawing.id)} />
        <Button label={m.native_close()} onPress={close} />
      </View>
    </> };
    if (drawing?.state === 'ready' && drawing.id) {
      const { id } = drawing;
      return { key: `ready:${id}`, body: <>
        <Text style={[styles.name, { color: p.ink }]} accessibilityLiveRegion="polite">{m.assistant_create_ready()}</Text>
        <ReadyDrawing server={server} look={look} id={id} />
        {failure}
        <View style={styles.actions}>
          <Button kind="primary" label={m.assistant_create_use()} busy={busy} onPress={() => wear(drawing, id)} />
          {again(drawing)}
          <Button kind="ghost" label={m.assistant_create_discard()} disabled={busy} onPress={drop(drawing.id)} />
        </View>
      </> };
    }
    if (drawing?.state === 'failed') return { key: 'failed', body: <>
      {failure ?? problem(drawing.error ? errorText(drawing.error) : m.assistant_create_err_failed(), drawing.error?.code)}
      <View style={styles.actions}>
        {again(drawing)}
        <Button kind="ghost" label={m.assistant_create_discard()} disabled={busy} onPress={drop(drawing.id)} />
      </View>
    </> };
    return { key: 'start', body: <>
      <Choice icon="Camera" title={m.assistant_create_photo()} hint={m.assistant_create_photo_hint()} disabled={busy} onPress={withCodex(() => go('photo'))} />
      <Choice icon="Image" title={m.assistant_create_image()} hint={m.assistant_create_image_hint()} disabled={busy} onPress={sendImage} />
      <Choice icon="Pencil" title={m.assistant_create_describe()} hint={m.assistant_create_describe_hint()} disabled={busy} onPress={withCodex(() => go('describe'))} />
      {failure}
      {readError ? <LookNotice text={readError} failed action={m.assistant_retry()} onPress={() => void read()} /> : null}
    </> };
  };
  // Saindo, o cartão segue com o que mostrava: o passo que muda ao fechar piscaria na saída.
  if (open) {
    const { key, body } = view();
    last.current = <Reveal key={key} style={styles.step}>{body}</Reveal>;
  }
  return <Modal visible={open} transparent animationType={reduced ? 'none' : 'fade'} statusBarTranslucent onRequestClose={close}
    onDismiss={() => { if (leaving.current) { leaving.current = false; onAccounts(); } }}>
    {/* O `accessibilityViewIsModal` fica em volta dos dois: só no cartão, o VoiceOver perderia o Fechar do fundo, a saída de todos os passos. */}
    <KeyboardAvoidingView behavior="padding" style={styles.backdrop} accessibilityViewIsModal onAccessibilityEscape={close}>
      <Pressable style={StyleSheet.absoluteFill} onPress={close} accessibilityRole="button" accessibilityLabel={m.native_close()} />
      <View style={[styles.card, { backgroundColor: superficie(theme, 1), borderColor: p.line2 }]}>
        <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{m.assistant_create_title()}</Text>
        {/* Rola quando o teclado aperta o cartão, e o toque no botão vale com ele aberto. */}
        <ScrollView style={styles.scroll} keyboardShouldPersistTaps="handled">{last.current}</ScrollView>
      </View>
    </KeyboardAvoidingView>
  </Modal>;
}

function Choice({ icon, title, hint, disabled, onPress }: { icon: IconName; title: string; hint: string; disabled: boolean; onPress: () => void }) {
  const p = usePalette();
  return <Tap label={title} hint={hint} disabled={disabled} scale={0.98} onPress={onPress} style={[styles.choice, { backgroundColor: p.s2, borderColor: p.line }]}>
    <Icon name={icon} size={20} color={p.acc2} />
    <View style={styles.choiceText}>
      <Text style={[styles.name, { color: p.ink }]}>{title}</Text>
      <Text style={[styles.text, { color: p.sub }]}>{hint}</Text>
    </View>
  </Tap>;
}

/** O desenho grande, sobre o fundo que as peças têm com a cor da pessoa. */
function ReadyDrawing({ server, look, id }: { server: Server; look: AssistantLook; id: string }) {
  const piece = useLookPalette(look);
  const [failed, setFailed] = useState(false);
  return <View style={[styles.ready, { backgroundColor: piece.s1, borderColor: piece.line2 }]}>
    {failed ? <LookNotice text={m.assistant_look_image_failed()} action={m.assistant_look_image_retry()} onPress={() => setFailed(false)} />
      : <DrawingImage server={server} id={id} label={m.assistant_create_ready_alt()} style={styles.readyImage} onError={() => setFailed(true)} />}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  backdrop: { flex: 1, justifyContent: 'center', padding: theme.base.space[4], backgroundColor: theme.ink.scrim },
  card: { maxHeight: '90%', borderWidth: 1, borderRadius: theme.base.radius.xl, padding: theme.base.space[4], gap: theme.base.space[3] },
  title: { ...theme.type.heading },
  scroll: { flexGrow: 0, flexShrink: 1 },
  step: { gap: theme.base.space[3] },
  choice: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 60, paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2],
    borderWidth: 1, borderRadius: theme.base.radius.lg },
  choiceText: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  text: { fontSize: theme.base.text.xs, lineHeight: 18 },
  middle: { textAlign: 'center' },
  problem: { alignItems: 'flex-start', gap: theme.base.space[2] },
  working: { alignItems: 'center', gap: theme.base.space[3], paddingVertical: theme.base.space[4] },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  centered: { justifyContent: 'center' },
  // Com teto o campo rola por dentro, e o botão não some atrás do teclado num texto longo.
  input: { minHeight: 88, maxHeight: 140, borderWidth: 1, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[3],
    fontSize: theme.base.text.sm, lineHeight: 22 },
  ready: { height: 240, alignItems: 'center', justifyContent: 'center', padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.lg },
  readyImage: { width: '100%', height: '100%' },
}));
