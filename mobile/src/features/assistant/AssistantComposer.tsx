import { useEffect, useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useIsFocused } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { MAX_ATTACHMENTS, type Server } from '@hangar/core';
import { ComposerActions, ComposerBox, ComposerDock, ComposerInput } from '../../chat/ComposerField';
import { AttachSheet } from '../../ui/AttachSheet';
import type { PickedAttachment } from '../../ui/attachmentPicker';
import {
  AttachmentStrip, createAttachmentSlot, dropCopy, updateSlot, useComposerAttachments,
} from '../attachments/composerAttachments';
import { DictationStyleMenu, useDictationStyleLabel } from '../ditado/EstiloPill';
import { useHomeDictation } from '../create/useHomeDictation';
import * as m from '@hangar/core/src/paraglide/messages';

/**
 * O compositor das conversas (campo, anexo pelo +, microfone com estilo no toque longo, Enviar) sem o que é de
 * sessão: modelo, fila, comandos e permissão. O ditado é o da tela inicial: só transcreve, sem sessão.
 * `onSend` devolve se a mensagem saiu: só então o campo e os anexos limpam.
 */
export function AssistantComposer({ server, sending, onSend }: {
  server: Server; sending: boolean; onSend: (text: string, attachments: readonly PickedAttachment[]) => Promise<boolean>;
}) {
  const [text, setText] = useState('');
  const [slot] = useState(createAttachmentSlot);
  const {
    attachments, copying, error: attachError, setError: setAttachError, pick, remove: removeAttachment, paste, pasteClipboard,
  } = useComposerAttachments(slot, { limit: { max: MAX_ATTACHMENTS, error: () => m.assistant_attachments_max({ max: MAX_ATTACHMENTS }) } });
  // Saindo da tela, as cópias do campo já não servem a ninguém; com o envio em curso, o upload ainda lê delas.
  const sendingRef = useRef(sending);
  sendingRef.current = sending;
  useEffect(() => () => {
    if (sendingRef.current) return;
    for (const a of slot.attachments) dropCopy(a.uri);
    updateSlot(slot, { attachments: [], generation: slot.generation + 1 });
  }, [slot]);
  const [attachOpen, setAttachOpen] = useState(false);
  const [styleOpen, setStyleOpen] = useState(false);
  const [focused, setFocused] = useState(false);
  const styleLabel = useDictationStyleLabel(server);
  const dictation = useHomeDictation(server, (spoken) => {
    setText((current) => (current.trim() ? `${current.trimEnd()} ${spoken}` : spoken));
  });
  // Sair da tela (Conectar, abrir a sessão do cartão) com o microfone aberto para e transcreve, como na conversa.
  const screenFocused = useIsFocused();
  const { gravando, stop } = dictation;
  useEffect(() => { if (!screenFocused && gravando) void stop(); }, [screenFocused, gravando, stop]);

  const remove = (uri: string) => {
    setAttachError('');
    removeAttachment(uri);
  };

  const recording = dictation.gravando || dictation.transcribing;
  const canSend = !sending && !recording && copying === 0 && (!!text.trim() || attachments.length > 0);
  const submit = async () => {
    if (!canSend) return;
    const sent = attachments;
    if (!(await onSend(text.trim(), sent))) return;
    setText('');
    setAttachError('');
    // Entregue, a cópia de cada anexo já não serve a ninguém.
    for (const a of sent) removeAttachment(a.uri);
  };

  return <>
    <ComposerDock style={styles.dock}>
      <ComposerBox focused={focused} recording={dictation.gravando}
        field={<ComposerInput value={text} onChangeText={setText} placeholder={m.assistant_placeholder()} accessibilityLabel={m.assistant_placeholder()}
          editable={!sending} onFocus={() => setFocused(true)} onBlur={() => setFocused(false)}
          recording={dictation.gravando} rms={dictation.rms} onCancelRecording={dictation.cancel}
          onPaste={(files, error) => {
            if (sending || dictation.gravando) return;
            paste(files, error);
          }} />}
        below={dictation.transcribing || dictation.error || attachError ? <>
          {dictation.transcribing ? <Text style={styles.meta} accessibilityLiveRegion="polite">{m.composer_transcrevendo_audio()}</Text> : null}
          {dictation.error ? <View style={styles.errorRow}>
            <Text style={[styles.error, styles.flex]} accessibilityRole="alert">{dictation.error}</Text>
            {dictation.canRetry ? <Pressable onPress={dictation.retry} style={styles.retry} accessibilityRole="button">
              <Text style={styles.retryText}>{m.composer_transcrever_de_novo()}</Text>
            </Pressable> : null}
          </View> : null}
          {attachError ? <Text style={styles.error} accessibilityRole="alert">{attachError}</Text> : null}
        </> : null}
        footer={<ComposerActions attach={{ onPress: () => setAttachOpen(true), disabled: sending || dictation.gravando }}
          mic={{ onPress: () => void dictation.toggle(), disabled: sending || dictation.transcribing, busy: dictation.transcribing, showBusy: true,
            recording: dictation.gravando, styleLabel, onStyle: () => setStyleOpen(true) }}
          settings={null}
          send={{ label: m.assistant_send(), disabled: !canSend, busy: sending || copying > 0, showBusy: true, onPress: () => void submit() }} />}>
        <AttachmentStrip attachments={attachments} onRemove={remove} disabled={sending} />
      </ComposerBox>
    </ComposerDock>
    <DictationStyleMenu open={styleOpen} onClose={() => setStyleOpen(false)} server={server} />
    <AttachSheet open={attachOpen} onClose={() => setAttachOpen(false)} onPick={pick} multiple onError={setAttachError}
      onPaste={() => pasteClipboard((pasted) => setText((current) => current + pasted))}
      dictationStyle={{ label: styleLabel, onPress: () => setStyleOpen(true) }} />
  </>;
}

const styles = StyleSheet.create((theme) => ({
  dock: { paddingBottom: theme.base.space[2] },
  meta: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  errorRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], flexWrap: 'wrap' },
  flex: { flex: 1 },
  error: { color: theme.tokens.status.error, fontSize: theme.base.text.sm },
  retry: { minHeight: 44, justifyContent: 'center', borderWidth: 1, borderColor: theme.tokens.border.subtle, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2] },
  retryText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.accent.base },
}));
