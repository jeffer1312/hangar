import type { ReactNode } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { agentName, benchElapsed } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { useSettingsColors } from '../config/colors';

// As peças do pedido que a animação da novidade `fazer-um-pedido` também desenha: nada aqui abre página nem fala com o servidor.

export function PromptBubble({ prompt, extras = '' }: { prompt: string; extras?: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={[styles.bubble, { backgroundColor: theme.tokens.bubbleUser }]}>
    <Text selectable style={[styles.body, { color: c.text }]}>{prompt}</Text>
    {extras ? <Text style={[styles.small, { color: c.muted }]}>{extras}</Text> : null}
  </View>;
}

export function Letter({ children }: { children: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={[styles.letter, { backgroundColor: c.text }]}><Text style={[styles.letterText, { color: theme.tokens.text.inverse }]}>{children}</Text></View>;
}

export function AnswerCard({ label, head, mark, children }: { label: string; head: ReactNode; mark?: 'win' | 'lose'; children: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View accessibilityLabel={label} style={[styles.card, { borderColor: mark === 'win' ? theme.tokens.status.success : c.borderStrong }, mark === 'lose' && styles.lost]}>
    <View style={[styles.head, { borderBottomColor: c.border }]}>{head}</View>
    {children}
  </View>;
}

/** O que vai embaixo da resposta, dentro do cartão. */
export function AnswerFoot({ children }: { children: ReactNode }) {
  const c = useSettingsColors();
  return <View style={[styles.foot, { borderTopColor: c.border }]}>{children}</View>;
}

/** Quem fez a resposta e quanto levou, no cabeçalho do cartão. */
export function MadeBy({ harness, name, letter, seconds }: { harness: string; name: string; letter: string; seconds: number | null }) {
  const c = useSettingsColors();
  return <>
    {harness ? <ProviderGlyph provider={harness} size={30} /> : <Letter>{letter}</Letter>}
    <View style={styles.grow}>
      <Text accessibilityRole="header" style={[styles.name, { color: c.text }]}>{name}</Text>
      <Text style={[styles.small, { color: c.faint }]}>{m.native_bench_request_made_by({ agent: harness ? agentName(harness) : name, letter })}</Text>
    </View>
    {seconds === null ? null : <Text style={[styles.small, { color: c.muted }]}>{benchElapsed(seconds)}</Text>}
  </>;
}

const styles = StyleSheet.create((theme) => ({
  bubble: { alignSelf: 'flex-end', maxWidth: '88%', paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3], gap: theme.base.space[1],
    borderRadius: theme.base.radius.xl, borderBottomRightRadius: theme.base.radius.sm },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  grow: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  card: { borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  lost: { opacity: 0.62 },
  head: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[2], borderBottomWidth: 1 },
  letter: { width: 30, height: 30, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  letterText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold },
  foot: { flexDirection: 'row', gap: theme.base.space[2], padding: theme.base.space[2], borderTopWidth: 1 },
}));
