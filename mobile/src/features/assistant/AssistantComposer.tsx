import { useContext, useEffect, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useIsFocused } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import {
  ASSISTANT_MAX_MENTIONS, MAX_ATTACHMENTS, insertSessionMention, mentionQueryAt, reconcileSessionMentions,
  removeSessionMention, type AssistantSessionMention, type RankedSessionMention, type Server,
} from '@hangar/core';
import { ComposerActions, ComposerBox, ComposerDock, ComposerInput } from '../../chat/ComposerField';
import { SessionMentionSuggest, SessionMentionTray, useSessionMentionCandidates } from '../../chat/SessionMentionSuggest';
import { AttachSheet } from '../../ui/AttachSheet';
import type { PickedAttachment } from '../../ui/attachmentPicker';
import { AttachmentStrip, createAttachmentSlot, dropCopy, updateSlot, useComposerAttachments } from '../attachments/composerAttachments';
import { DictationStyleMenu, useDictationStyleLabel } from '../ditado/EstiloPill';
import { useHomeDictation } from '../create/useHomeDictation';
import { useServers } from '../../stores/servers';
import { assistantDraft, patchAssistantDraft, useAssistantDraft, useAssistantSnapshot, type AssistantDraftFiles } from './model';
import { SuggestionIdentities } from './SuggestionCard';
import * as m from '@hangar/core/src/paraglide/messages';

/**
 * O compositor das conversas (campo, anexo pelo +, microfone com estilo no toque longo, Enviar) sem o que é de
 * sessão: modelo, fila, comandos e permissão. O ditado é o da tela inicial: só transcreve, sem sessão.
 * `onSend` devolve se a mensagem saiu: só então o campo e os anexos limpam. Texto e anexos são o rascunho da máquina
 * (`useAssistantSnapshot`): sobrevivem ao campo que desmonta, e as cópias só somem quando a mensagem sai ou o anexo é removido.
 */
export function AssistantComposer({ server, sending, onSend }: {
  server: Server; sending: boolean;
  onSend: (text: string, attachments: readonly PickedAttachment[], mentions: readonly AssistantSessionMention[]) => Promise<boolean>;
}) {
  const draft = useAssistantDraft(server.id);
  const text = draft.text;
  const mentions = draft.mentions;
  const identities = useContext(SuggestionIdentities);
  const [cursor, setCursor] = useState(text.length);
  const setText = (next: string | ((current: string) => string)) => {
    const prev = assistantDraft(server.id);
    const updated = typeof next === 'function' ? next(prev.text) : next;
    patchAssistantDraft(server.id, { text: updated, mentions: reconcileSessionMentions(updated, prev.mentions) });
  };
  const mentionMatch = !sending ? mentionQueryAt(text, Math.min(cursor, text.length)) : null;
  const { sessions: mentionSessions, offlineMachines, loading: mentionsLoading } = useSessionMentionCandidates({
    hostServerId: server.id,
    identities,
    query: mentionMatch?.query ?? null,
  });
  const pickMention = (candidate: RankedSessionMention) => {
    if (!mentionMatch) return;
    const prev = assistantDraft(server.id);
    const inserted = insertSessionMention(prev.text, mentionMatch, candidate, prev.mentions, ASSISTANT_MAX_MENTIONS);
    if (inserted.limited || !inserted.mention) return;
    patchAssistantDraft(server.id, { text: inserted.text, mentions: inserted.mentions });
    setCursor(inserted.cursor);
  };
  const removeMention = (target: string) => {
    const prev = assistantDraft(server.id);
    const next = removeSessionMention(prev.text, prev.mentions, target);
    patchAssistantDraft(server.id, { text: next.text, mentions: next.mentions });
  };
  const slot = assistantDraftFiles(server.id).slot;
  const {
    attachments, copying, error: attachError, setError: setAttachError, pick, remove: removeAttachment, paste, pasteClipboard,
  } = useComposerAttachments(slot, { limit: { max: MAX_ATTACHMENTS, error: () => m.assistant_attachments_max({ max: MAX_ATTACHMENTS }) } });
  const [attachOpen, setAttachOpen] = useState(false);
  const [styleOpen, setStyleOpen] = useState(false);
  const [focused, setFocused] = useState(false);
  const styleLabel = useDictationStyleLabel(server);
  // O texto vai ao rascunho guardado da máquina em que a fala começou: a que termina depois de abrir Ajustes ainda chega
  // ao campo que remonta, e a troca de máquina no meio não a leva para a nova. Máquina removida no meio não volta a ter rascunho.
  const dictation = useHomeDictation(server, (spoken, serverId) => {
    if (!useServers.getState().servers.some((s) => s.id === serverId)) return;
    const current = assistantDraft(serverId).text;
    patchAssistantDraft(serverId, { text: current.trim() ? `${current.trimEnd()} ${spoken}` : spoken });
  }, { deliverAfterUnmount: true });
  // Sair da tela (Conectar, abrir a sessão do cartão) com o microfone aberto para e transcreve, como na conversa.
  const screenFocused = useIsFocused();
  const { gravando, stop } = dictation;
  useEffect(() => { if (!screenFocused && gravando) void stop(); }, [screenFocused, gravando, stop]);

  const remove = (uri: string) => {
    setAttachError('');
    removeAttachment(uri);
    assistantDraftFiles(server.id).published.delete(uri);
  };

  const recording = dictation.gravando || dictation.transcribing;
  const canSend = !sending && !recording && copying === 0 && (!!text.trim() || attachments.length > 0);
  const submit = async () => {
    if (!canSend) return;
    const sent = attachments;
    const draftText = text.trimEnd();
    const sentMentions = reconcileSessionMentions(text.trim(), mentions);
    if (!(await onSend(text.trim(), sent, sentMentions))) return;
    // Pelo rascunho guardado: o campo pode ter desmontado durante o envio, e o que remontou mostra o campo limpo. Sai só o
    // que o envio levou: a fala de um ditado anterior que chegou durante ele fica para o próximo.
    setText((current) => (current.startsWith(draftText) ? current.slice(draftText.length).trimStart() : current));
    setAttachError('');
    // Entregue, a cópia de cada anexo já não serve a ninguém.
    for (const a of sent) removeAttachment(a.uri);
  };

  return <>
    <ComposerDock style={styles.dock}>
      <ComposerBox focused={focused} recording={dictation.gravando} lastMinute={dictation.limit?.lastMinute}
        field={<ComposerInput value={text} onChangeText={(v) => { setText(v); setCursor(v.length); }}
          onSelectionChange={(e) => {
            const sel = e.nativeEvent.selection;
            setCursor(sel.start === sel.end ? sel.end : -1);
          }}
          placeholder={m.assistant_placeholder()} accessibilityLabel={m.assistant_placeholder()}
          editable={!sending} onFocus={() => setFocused(true)} onBlur={() => setFocused(false)}
          recording={dictation.gravando} rms={dictation.rms} limit={dictation.limit} onCancelRecording={dictation.cancel}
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
        <SessionMentionSuggest query={mentionMatch?.query ?? null} sessions={mentionSessions}
          loading={mentionsLoading} offlineMachines={offlineMachines} onPickSession={pickMention} />
        <SessionMentionTray mentions={mentions} disabled={sending} onRemove={removeMention} />
        <AttachmentStrip attachments={attachments} onRemove={remove} disabled={sending} />
      </ComposerBox>
    </ComposerDock>
    <DictationStyleMenu open={styleOpen} onClose={() => setStyleOpen(false)} server={server} />
    <AttachSheet open={attachOpen} onClose={() => setAttachOpen(false)} onPick={pick} onError={setAttachError}
      onPaste={() => pasteClipboard((pasted) => setText((current) => current + pasted))}
      dictationStyle={{ label: styleLabel, onPress: () => setStyleOpen(true) }} />
  </>;
}

/** Os anexos do rascunho de uma máquina. Guardados sem avisar ninguém: o slot avisa os próprios ouvintes, e criá-lo
 * enquanto o campo desenha não pode mexer no estado. */
export function assistantDraftFiles(serverId: string): AssistantDraftFiles {
  const all = useAssistantSnapshot.getState().draftFiles;
  let files = all.get(serverId);
  if (!files) { files = { slot: createAttachmentSlot(), published: new Map() }; all.set(serverId, files); }
  return files;
}

/** Antes de esquecer as máquinas removidas: apaga as cópias dos anexos do rascunho delas. As que um envio em curso leva
 * só saem quando ele termina. */
export function releaseAssistantDraftFiles(ids: readonly string[]): void {
  const { drafts, draftFiles } = useAssistantSnapshot.getState();
  for (const id of ids) {
    const slot = draftFiles.get(id)?.slot;
    if (!slot) continue;
    // A cópia ainda em andamento se apaga sozinha ao terminar: a geração nova diz que o campo dela já não existe.
    updateSlot(slot, { generation: slot.generation + 1 });
    const drop = () => {
      for (const a of slot.attachments) dropCopy(a.uri);
      updateSlot(slot, { attachments: [] });
    };
    if (!drafts[id]?.sending) { drop(); continue; }
    // O fim do envio regrava `sending: false` no rascunho já esquecido: aí as cópias saem, e o rascunho vazio também.
    const stop = useAssistantSnapshot.subscribe((s) => {
      if (s.drafts[id]?.sending !== false) return;
      stop();
      drop();
      useAssistantSnapshot.setState((now) => (now.drafts[id]?.text ? {}
        : { drafts: Object.fromEntries(Object.entries(now.drafts).filter(([key]) => key !== id)) }));
    });
  }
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
