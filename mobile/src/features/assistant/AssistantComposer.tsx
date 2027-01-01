import { useContext, useEffect, useState } from 'react';
import { Text } from 'react-native';
import { useIsFocused } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  ASSISTANT_MAX_MENTIONS, MAX_ATTACHMENTS, insertSessionMention, mentionQueryAt, reconcileSessionMentions,
  removeSessionMention, type AssistantSessionMention, type RankedSessionMention, type Server,
} from '@hangar/core';
import { ComposerActions, ComposerBox, ComposerDock, ComposerInput } from '../../chat/ComposerField';
import { VoiceAttachments } from '../../chat/VoiceAttachments';
import { SessionMentionSuggest, SessionMentionTray, useSessionMentionCandidates } from '../../chat/SessionMentionSuggest';
import { useWriting } from '../../chat/useWriting';
import { AttachSheet } from '../../ui/AttachSheet';
import type { PickedAttachment } from '../../ui/attachmentPicker';
import { AttachmentStrip, createAttachmentSlot, dropCopy, updateSlot, useComposerAttachments } from '../attachments/composerAttachments';
import { DictationStyleMenu, useDictationStyleLabel } from '../ditado/EstiloPill';
import { useHomeDictation } from '../create/useHomeDictation';
import { useServers } from '../../stores/servers';
import { assistantDraft, patchAssistantDraft, useAssistantDraft, useAssistantSnapshot, type AssistantDraftFiles } from './model';
import { SuggestionIdentities } from './SuggestionCard';
import { VoiceOrbSlot } from '../voice/VoiceOrbSlot';
import * as m from '@hangar/core/src/paraglide/messages';

/**
 * O compositor das conversas (campo, anexo pelo +, microfone com estilo no toque longo, Enviar) sem o que é de
 * sessão: modelo, fila, comandos e permissão. O ditado é o da tela inicial: só transcreve, sem sessão.
 * `onSend` devolve se a mensagem saiu: só então o campo e os anexos limpam. Texto e anexos são o rascunho da máquina
 * (`useAssistantSnapshot`): sobrevivem ao campo que desmonta, e as cópias só somem quando a mensagem sai ou o anexo é removido.
 * `orb` falso: a orbe da chamada já está na tela, no lugar do personagem.
 */
export function AssistantComposer({ server, sending, orb = true, onSend }: {
  server: Server; sending: boolean; orb?: boolean;
  onSend: (text: string, attachments: readonly PickedAttachment[], mentions: readonly AssistantSessionMention[]) => Promise<boolean>;
}) {
  const { theme } = useUnistyles();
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
  const [writing, setAtField] = useWriting();
  const styleLabel = useDictationStyleLabel(server);
  // Vai ao rascunho da máquina em que a fala começou, com a tela fechada ou noutra máquina. Removida no meio, ela não volta a
  // ter rascunho.
  const dictation = useHomeDictation(server, (spoken, serverId) => {
    if (!useServers.getState().servers.some((s) => s.id === serverId)) return false;
    const { text: typed } = assistantDraft(serverId);
    if (patchAssistantDraft(serverId, { text: typed.trim() ? `${typed.trimEnd()} ${spoken}` : spoken })) return;
    // Sem ir ao disco, quem fica é o áudio: os dois juntos dobrariam a fala.
    patchAssistantDraft(serverId, { text: typed });
    return false;
  }, { screen: 'assistant', deliverAfterUnmount: true });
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
    {orb ? <VoiceOrbSlot /> : null}
    <ComposerDock style={styles.dock}>
      <ComposerBox focused={focused} recording={dictation.gravando} lastMinute={dictation.limit?.lastMinute}
        underBox={theme.base.space[2]}
        popup={!writing || !mentionMatch || dictation.gravando ? null : <SessionMentionSuggest query={mentionMatch.query} sessions={mentionSessions}
          loading={mentionsLoading} offlineMachines={offlineMachines} onPickSession={pickMention} />}
        field={<ComposerInput value={text} onChangeText={(v) => { setAtField(true); setText(v); setCursor(v.length); }}
          onSelectionChange={(e) => {
            const sel = e.nativeEvent.selection;
            setCursor(sel.start === sel.end ? sel.end : -1);
          }}
          placeholder={m.assistant_placeholder()} accessibilityLabel={m.assistant_placeholder()}
          editable={!sending} onFocus={() => { setFocused(true); setAtField(true); }} onBlur={() => { setFocused(false); setAtField(false); }}
          recording={dictation.gravando} rms={dictation.rms} limit={dictation.limit} onCancelRecording={dictation.cancel}
          onPaste={(files, error) => {
            if (sending || dictation.gravando) return;
            paste(files, error);
          }} />}
        below={dictation.busyText || dictation.voices.length || dictation.undo || dictation.error || attachError ? <>
          {/* O Assistente só entrega imagem ao modelo: a fala espera a transcrição, em vez de ir como áudio. */}
          <VoiceAttachments voices={dictation.voices} busy={dictation.busyText} label={dictation.silent ? m.composer_transcricao_vazia() : m.dictation_audio_kept()}
            disabled={sending || dictation.gravando}
            onRetry={dictation.retry} onRemove={dictation.discardPending} onUndo={dictation.undo} />
          {dictation.error ? <Text style={styles.error} accessibilityRole="alert">{dictation.error}</Text> : null}
          {attachError ? <Text style={styles.error} accessibilityRole="alert">{attachError}</Text> : null}
        </> : null}
        footer={<ComposerActions attach={{ onPress: () => setAttachOpen(true), disabled: sending || dictation.gravando }}
          mic={{ onPress: () => void dictation.toggle(), disabled: sending || dictation.transcribing, busy: dictation.transcribing, showBusy: true,
            recording: dictation.gravando, styleLabel, onStyle: () => setStyleOpen(true) }}
          settings={null}
          send={{ label: m.assistant_send(), disabled: !canSend, busy: sending || copying > 0, showBusy: true, onPress: () => void submit() }} />}>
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
  error: { color: theme.tokens.status.error, fontSize: theme.base.text.sm },
}));
