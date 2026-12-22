import { memo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { dismissOwnerAsk, errorText, relativeTime, type SessionInfo } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../stores/servers';
import { useSessions } from '../stores/sessions';
import { Icon } from '../ui/Icon';
import { toast } from '../ui/Toast';
import { InlineText } from './InlineText';

type Rows = { rows: (Pick<SessionInfo, 'name' | 'owner_ask'> & { serverId: string })[] };

export const ownerAskOf = (s: Rows, serverId: string, name: string) =>
  s.rows.find((r) => r.serverId === serverId && r.name === name)?.owner_ask ?? null;

/** O pedido da sessão ao dono, dentro da caixa de mensagem: a pergunta, as respostas prontas e o X que o dispensa. */
export const OwnerAskBox = memo(function OwnerAskBox({ serverId, name, disabled, onReply }: {
  serverId: string;
  name: string;
  disabled: boolean;
  /** Devolve se a resposta saiu. */
  onReply: (text: string) => Promise<boolean>;
}) {
  const { theme } = useUnistyles();
  const ask = useSessions((s) => ownerAskOf(s, serverId, name));
  const [dismissing, setDismissing] = useState(false);
  // O pedido só sai da lista na rodada seguinte: até lá um segundo toque mandaria outra resposta.
  const [answeredAt, setAnsweredAt] = useState<number | null>(null);
  if (!ask) return null;
  const blocked = disabled || answeredAt === ask.at;
  const answer = (reply: string) => void onReply(reply).then((sent) => { if (sent) setAnsweredAt(ask.at); });
  const replies = ask.replies ?? [];
  const dismiss = () => {
    const server = useServers.getState().servers.find((s) => s.id === serverId);
    if (!server) return;
    setDismissing(true);
    dismissOwnerAsk(server, name, ask.at)
      .catch((e: unknown) => toast.erro(m.owner_ask_dismiss_failed({ n: errorText(e) })))
      .finally(() => setDismissing(false));
  };
  return (
    <View style={styles.box}>
      <View style={styles.head}>
        <View style={styles.halo}><View style={styles.dot} /></View>
        <Text style={styles.title}>{m.owner_ask_title()}</Text>
        <Text style={styles.when} numberOfLines={1}>{relativeTime(ask.at)}</Text>
        <Pressable onPress={dismiss} disabled={dismissing} hitSlop={8} accessibilityRole="button" accessibilityLabel={m.owner_ask_dismiss()}
          accessibilityState={{ disabled: dismissing, busy: dismissing }}
          style={({ pressed }) => [styles.close, pressed && styles.pressed, dismissing && styles.off]}>
          <Icon name="X" size={16} color={theme.tokens.text.muted} />
        </Pressable>
      </View>
      <InlineText style={styles.text}>{ask.reason}</InlineText>
      {replies.length ? <View style={styles.replies}>
        {replies.map((reply, i) => {
          const primary = i === replies.length - 1;
          return (
            <Pressable key={reply} onPress={() => answer(reply)} disabled={blocked} accessibilityRole="button" accessibilityState={{ disabled: blocked }}
              style={({ pressed }) => [styles.reply, primary && styles.primary, pressed && (primary ? styles.primaryPressed : styles.pressed), blocked && styles.off]}>
              <Text style={[styles.replyText, primary && styles.primaryText]}>{reply}</Text>
            </Pressable>
          );
        })}
      </View> : null}
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  box: {
    gap: theme.base.space[2],
    paddingBottom: theme.base.space[3],
    borderBottomWidth: 1,
    borderBottomColor: theme.tokens.border.default,
  },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  halo: {
    width: 13,
    height: 13,
    borderRadius: theme.base.radius.full,
    backgroundColor: theme.tokens.accent.dim,
    alignItems: 'center',
    justifyContent: 'center',
  },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.accent.base },
  title: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.accent.base },
  when: { flex: 1, fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  close: { width: 28, height: 28, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  text: { fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  replies: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  reply: {
    minHeight: 44,
    maxWidth: '100%',
    paddingHorizontal: theme.base.space[3],
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    borderRadius: theme.base.radius.lg,
    alignItems: 'center',
    justifyContent: 'center',
  },
  replyText: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  primary: { backgroundColor: theme.tokens.accent.base, borderColor: theme.tokens.accent.base },
  primaryPressed: { backgroundColor: theme.tokens.accent.press, borderColor: theme.tokens.accent.press },
  primaryText: { fontWeight: theme.base.weight.semibold, color: theme.ink.onAccent },
  pressed: { backgroundColor: theme.tokens.bg.hover },
  off: { opacity: 0.45 },
}));
