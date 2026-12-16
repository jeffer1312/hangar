import { useEffect, useRef, useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { useIsFocused } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { formataErro, type Server } from '@hangar/core';
import { ComposerActions, ComposerBox, ComposerDock, ComposerInput } from '../../chat/ComposerField';
import { AttachmentPreview } from '../../ui/AttachmentPreview';
import { AttachSheet } from '../../ui/AttachSheet';
import { fromPastedFile, readClipboard, type PickedAttachment } from '../../ui/attachmentPicker';
import { DictationStyleMenu, useDictationStyleLabel } from '../ditado/EstiloPill';
import { useHomeDictation } from '../create/useHomeDictation';
import * as m from '@hangar/core/src/paraglide/messages';

/** O servidor recusa mensagem com mais anexos que isso. */
export const MAX_ATTACHMENTS = 10;

/**
 * O compositor das conversas (campo, anexo pelo +, microfone com estilo no toque longo, Enviar) sem o que é de
 * sessão: modelo, fila, comandos e permissão. O ditado é o da tela inicial: só transcreve, sem sessão.
 * `onSend` devolve se a mensagem saiu: só então o campo e os anexos limpam.
 */
export function AssistantComposer({ server, sending, onSend }: {
  server: Server; sending: boolean; onSend: (text: string, attachments: readonly PickedAttachment[]) => Promise<boolean>;
}) {
  const [text, setText] = useState('');
  const [attachments, setAttachmentsState] = useState<PickedAttachment[]>([]);
  // Escolher vários chega um por um no mesmo instante: cada um soma à lista mais nova, não à do render.
  const attachmentsRef = useRef(attachments);
  const setAttachments = (next: PickedAttachment[]) => { attachmentsRef.current = next; setAttachmentsState(next); };
  const [attachError, setAttachError] = useState('');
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

  const pick = (picked: PickedAttachment) => {
    const list = attachmentsRef.current;
    if (list.some((a) => a.uri === picked.uri)) return;
    if (list.length >= MAX_ATTACHMENTS) { setAttachError(m.assistant_attachments_max({ max: MAX_ATTACHMENTS })); return; }
    setAttachError('');
    setAttachments([...list, picked]);
  };
  const remove = (uri: string) => {
    setAttachError('');
    setAttachments(attachmentsRef.current.filter((a) => a.uri !== uri));
  };

  const recording = dictation.gravando || dictation.transcribing;
  const canSend = !sending && !recording && (!!text.trim() || attachments.length > 0);
  const submit = async () => {
    if (!canSend) return;
    const sent = attachments;
    if (!(await onSend(text.trim(), sent))) return;
    setText('');
    setAttachError('');
    setAttachments(attachmentsRef.current.filter((a) => !sent.includes(a)));
  };

  return <>
    <ComposerDock style={styles.dock}>
      <ComposerBox focused={focused} recording={dictation.gravando}
        field={<ComposerInput value={text} onChangeText={setText} placeholder={m.assistant_placeholder()} accessibilityLabel={m.assistant_placeholder()}
          editable={!sending} onFocus={() => setFocused(true)} onBlur={() => setFocused(false)}
          recording={dictation.gravando} rms={dictation.rms} onCancelRecording={dictation.cancel}
          onPaste={(files, error) => {
            if (sending || dictation.gravando) return;
            if (error) { setAttachError(formataErro(error) ?? error); return; }
            for (const f of files) pick(fromPastedFile(f));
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
          send={{ label: m.assistant_send(), disabled: !canSend, busy: sending, showBusy: true, onPress: () => void submit() }} />}>
        {attachments.length === 1 ? <AttachmentPreview attachment={attachments[0]} onRemove={() => remove(attachments[0].uri)} disabled={sending} />
          : attachments.length > 1 ? <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.strip}>
            {attachments.map((a) => <AttachmentPreview key={a.uri} attachment={a} onRemove={() => remove(a.uri)} disabled={sending} style={styles.tile} />)}
          </ScrollView> : null}
      </ComposerBox>
    </ComposerDock>
    <DictationStyleMenu open={styleOpen} onClose={() => setStyleOpen(false)} server={server} />
    <AttachSheet open={attachOpen} onClose={() => setAttachOpen(false)} onPick={pick} multiple onError={setAttachError}
      onPaste={() => {
        readClipboard()
          .then((pasted) => {
            if (pasted && typeof pasted !== 'string') pick(pasted);
            else if (pasted) setText((current) => current + pasted);
            else setAttachError(m.composer_colar_vazio());
          })
          .catch((e: unknown) => setAttachError(e instanceof Error && e.message ? e.message : m.composer_colar_falhou()));
      }}
      dictationStyle={{ label: styleLabel, onPress: () => setStyleOpen(true) }} />
  </>;
}

const styles = StyleSheet.create((theme) => ({
  dock: { paddingBottom: theme.base.space[2] },
  strip: { gap: theme.base.space[2] },
  tile: { width: 220 },
  meta: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  errorRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], flexWrap: 'wrap' },
  flex: { flex: 1 },
  error: { color: theme.tokens.status.error, fontSize: theme.base.text.sm },
  retry: { minHeight: 44, justifyContent: 'center', borderWidth: 1, borderColor: theme.tokens.border.subtle, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2] },
  retryText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.accent.base },
}));
