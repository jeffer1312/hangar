import { memo, useEffect, useState } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { discardsHeld, holdsQueue, waitsInConversation, waitsInQueue, writeHeld, type ChatEvent, type QuoteRef, type SessionInfo } from '@hangar/core';
import { chatStore } from '../stores/chat';
import { UserBubble } from './UserBubble';
import * as m from '@hangar/core/src/paraglide/messages';

// A ação vive separada: listas só de leitura não criam um store sem identidade de conversa.
function DiscardQueued({ id, text, sessionName, serverId }: { id: string; text: string; sessionName: string; serverId: string }) {
  const chat = chatStore(serverId, sessionName);
  const busy = chat.use((s) => s.queueBusy);
  const [action, setAction] = useState({ sending: false, error: null as string | null });
  const { sending, error } = action;
  const { theme } = useUnistyles();
  useEffect(() => {
    if (!action.error) return;
    const timer = setTimeout(() => setAction((current) => ({ ...current, error: null })), 6000);
    return () => clearTimeout(timer);
  }, [action]);
  const discard = async () => {
    if (chat.use.getState().queueBusy) return;
    setAction({ sending: true, error: null });
    const error = await chat.discardQueued(id);
    setAction({ sending: false, error });
  };
  return (
    <View style={styles.action}>
      <Pressable accessibilityRole="button" accessibilityLabel={m.native_queue_discard_message({ text: text.replace(/\s+/g, ' ').trim().slice(0, 80) })}
        accessibilityState={{ disabled: busy, busy: sending }} disabled={busy}
        onPress={() => void discard()} style={[styles.button, busy && styles.dim]}>
        {sending ? <ActivityIndicator size="small" color={theme.tokens.text.secondary} /> : null}
        <Text style={styles.label}>{m.native_queue_discard()}</Text>
      </Pressable>
      {error ? <Text accessibilityRole="alert" style={styles.error}>{error}</Text> : null}
    </View>
  );
}

// "Enviar agora" corta o turno, como o Orientar do painel, e usa a mesma ação (os erros aparecem no composer).
function SendNow({ id, text, sessionName, serverId }: { id: string; text: string; sessionName: string; serverId: string }) {
  const chat = chatStore(serverId, sessionName);
  const busy = chat.use((s) => s.queueBusy);
  return (
    <Pressable accessibilityRole="button" accessibilityLabel={m.queued_conversation_send_now_message({ text: text.replace(/\s+/g, ' ').trim().slice(0, 80) })}
      accessibilityState={{ disabled: busy }} disabled={busy} onPress={() => void chat.steerQueued(id)} style={styles.sendNowButton}>
      <Text style={[styles.sendNow, busy && styles.dim]}>{m.queued_conversation_send_now()}</Text>
    </Pressable>
  );
}

// O Codex não tem como cortar a vez dela: lá só "Em espera".
function ConversationWaiting({ id, text, sessionName, serverId, sendNow }: { id: string; text: string; sessionName?: string; serverId?: string; sendNow: boolean }) {
  return (
    <View style={styles.waiting}>
      <Text style={styles.muted}>{m.queued_conversation_waiting()}</Text>
      {sendNow && sessionName && serverId ? <>
        <Text style={styles.muted}> · </Text>
        <SendNow id={id} text={text} sessionName={sessionName} serverId={serverId} />
      </> : null}
    </View>
  );
}

export const QueuedBubble = memo(function QueuedBubble({ event, working, problem, provider, headless, sessionName, serverId, onQuoteClick }: {
  event: ChatEvent;
  onQuoteClick?: (ref: QuoteRef) => void;
  working: boolean;
  problem?: string | null;
  provider?: SessionInfo['provider'];
  headless?: boolean;
  sessionName?: string;
  serverId?: string;
}) {
  const queued = event.id.startsWith('queued-');
  const failed = event.desistiu === true;
  const settled = event.queued_consumed === true || event.queued_confirmed === true;
  const held = holdsQueue(event, problem);
  const conversation = waitsInConversation(event);
  const notes: string[] = [];
  let warning = false;
  if (!settled) {
    if (failed || event.id.startsWith('held:') || event.hook_error != null) {
      notes.push(event.hook_error ?? m.native_delivery_failed());
      warning = true;
    }
    if (failed) {
      notes.push(m.msg_nao_chegou_reenvie());
      warning = true;
    } else if (held) {
      notes.push(m.native_delivery_unproved());
      warning = true;
    } else if (queued && event.queued_delivered !== true && writeHeld(problem)) {
      notes.push(m.native_queue_held());
      warning = true;
    } else if (queued && event.queued_delivered !== true && problem === 'terminal_input_no_safe_delivery') {
      notes.push(m.native_no_safe_delivery());
      warning = true;
    } else if (queued && !conversation) {
      if (event.queued_delivered !== true) {
        notes.push(m.native_queued());
      } else if (!headless) {
        // Sessão sem terminal entrega direto no cano do processo: sem erro, a bolha fica limpa.
        notes.push(m.native_delivering());
      }
    }
  }
  const waiting = conversation && !held && !notes.length;

  return (
    <View>
      <View style={working && waitsInQueue(event, provider, headless) ? styles.dim : undefined}>
        <UserBubble text={event.text ?? ''} sessionName={sessionName} serverId={serverId} ts={event.ts}
          eventId={event.id} imageCount={event.image_count ?? 0} onQuoteClick={onQuoteClick} card={event.task_card} />
      </View>
      {notes.length ? <Text style={warning ? styles.noteWarning : styles.note}>{notes.join(' · ')}</Text> : null}
      {waiting ? <ConversationWaiting id={event.id.slice('queued-'.length)} text={event.text ?? ''} sessionName={sessionName} serverId={serverId}
        sendNow={provider !== 'codex'} /> : null}
      {queued && !settled && (failed || discardsHeld(event, problem)) && sessionName && serverId
        ? <DiscardQueued id={event.id.slice('queued-'.length)} text={event.text ?? ''} sessionName={sessionName} serverId={serverId} /> : null}
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  dim: { opacity: 0.5 },
  note: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted, textAlign: 'right', marginTop: theme.base.space[1] },
  noteWarning: { fontSize: theme.base.text.xs, color: theme.tokens.status.warning, textAlign: 'right', marginTop: theme.base.space[1] },
  waiting: { flexDirection: 'row', justifyContent: 'flex-end', alignItems: 'center', marginTop: theme.base.space[1] },
  muted: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  sendNowButton: { minHeight: 44, minWidth: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[2] },
  sendNow: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.accent.base },
  action: { alignItems: 'flex-end' },
  button: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[2] },
  label: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  error: { fontSize: theme.base.text.xs, color: theme.tokens.status.error, textAlign: 'right' },
}));
