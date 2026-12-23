import { memo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { dismissOwnerAsk, errorText, type SessionInfo } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../stores/servers';
import { useSessions } from '../stores/sessions';
import { Icon } from '../ui/Icon';
import { toast } from '../ui/Toast';

type Rows = { rows: (Pick<SessionInfo, 'name' | 'owner_ask'> & { serverId: string })[] };

export const ownerAskOf = (s: Rows, serverId: string, name: string) =>
  s.rows.find((r) => r.serverId === serverId && r.name === name)?.owner_ask ?? null;

/** A resposta sugerida pela sessão, pronta para enviar, e o X que dispensa o pedido. Sem sugestão, o pedido fica só na marca da lista. */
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
  const reply = ask?.replies?.at(-1);
  if (!ask || !reply) return null;
  const blocked = disabled || answeredAt === ask.at;
  const answer = () => void onReply(reply).then((sent) => { if (sent) setAnsweredAt(ask.at); });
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
      <Text style={styles.text}>{reply}</Text>
      <Pressable onPress={dismiss} disabled={dismissing} hitSlop={{ top: 8, bottom: 8, left: 8, right: 2 }} accessibilityRole="button" accessibilityLabel={m.owner_ask_dismiss()}
        accessibilityState={{ disabled: dismissing, busy: dismissing }}
        style={({ pressed }) => [styles.close, pressed && styles.pressed, dismissing && styles.off]}>
        <Icon name="X" size={16} color={theme.tokens.text.muted} />
      </Pressable>
      <Pressable onPress={answer} disabled={blocked} hitSlop={{ top: 4, bottom: 4, left: 2, right: 4 }} accessibilityRole="button" accessibilityLabel={`${m.pergunta_enviar()}: ${reply}`}
        accessibilityState={{ disabled: blocked }}
        style={({ pressed }) => [styles.send, pressed && styles.sendPressed, blocked && styles.off]}>
        <Icon name="ArrowUp" size={15} color={theme.ink.onAccent} />
        <Text style={styles.sendText}>{m.pergunta_enviar()}</Text>
      </Pressable>
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  box: {
    flexDirection: 'row',
    alignItems: 'flex-start',
    gap: theme.base.space[1],
    padding: theme.base.space[2],
    paddingLeft: theme.base.space[3],
    borderRadius: theme.base.radius.lg,
    backgroundColor: theme.tokens.bg.hover,
  },
  // Sem corte: a pessoa não envia texto que não leu.
  text: { flex: 1, paddingVertical: theme.base.space[2], fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  close: { width: 34, height: 36, borderRadius: theme.base.radius.lg, alignItems: 'center', justifyContent: 'center' },
  send: {
    minHeight: 36,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.lg,
    backgroundColor: theme.tokens.accent.base,
  },
  sendPressed: { backgroundColor: theme.tokens.accent.press },
  sendText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.ink.onAccent },
  pressed: { backgroundColor: theme.tokens.bg.elevated },
  off: { opacity: 0.45 },
}));
