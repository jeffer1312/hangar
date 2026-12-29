import type { ReactNode } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import Animated, { Easing, FadeInDown, FadeOutDown, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { accountMatchRange } from '@hangar/core';
import { HangarMark } from '../ui/HangarMark';
import { hasProviderMark, providerColor, ProviderGlyph } from '../ui/ProviderGlyph';

const EASE_OUT = Easing.bezier(0.23, 1, 0.32, 1);

/** O cartão solto das sugestões do campo (`@` e `/`): cresce com o conteúdo até o espaço que houver e rola. */
export function SuggestCard({ label, children }: { label: string; children: ReactNode }) {
  const { theme, rt } = useUnistyles();
  const reduced = useReducedMotion();
  const dark = rt.themeName === 'dark';
  return (
    <Animated.View
      entering={reduced ? undefined : FadeInDown.duration(160).easing(EASE_OUT)}
      exiting={reduced ? undefined : FadeOutDown.duration(110).easing(EASE_OUT)}
      style={[styles.card, {
        // Quase sólido, como o painel preso às pílulas: a conversa atrás não pode atravessar a lista.
        backgroundColor: `rgba(${theme.tokens.glass.panelRgb.join(',')},${dark ? 0.97 : 0.98})`,
        borderColor: theme.tokens.border.default,
        boxShadow: `0 8px 28px rgba(0,0,0,${dark ? 0.4 : 0.16})`,
      }]}
    >
      <ScrollView style={styles.scroll} contentContainerStyle={styles.content} keyboardShouldPersistTaps="always" nestedScrollEnabled accessibilityLabel={label}>
        {children}
      </ScrollView>
    </Animated.View>
  );
}

/** O texto com o trecho digitado em destaque. */
export function Highlighted({ text, query }: { text: string; query: string }) {
  const { theme } = useUnistyles();
  const range = accountMatchRange(text, query);
  if (!range) return text;
  return <>
    {text.slice(0, range[0])}
    <Text style={{ color: theme.tokens.accent.base, fontWeight: theme.base.weight.semibold }}>{text.slice(...range)}</Text>
    {text.slice(range[1])}
  </>;
}

export function SuggestHeading({ children }: { children: ReactNode }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.heading, { color: theme.tokens.text.muted }]} accessibilityRole="header" numberOfLines={1}>{children}</Text>;
}

/** O quadrado à esquerda da linha. */
export function SuggestTile({ children, color }: { children: ReactNode; color?: string }) {
  const { theme } = useUnistyles();
  return <View style={[styles.tile, { backgroundColor: color ? `${color}2b` : theme.tokens.fillSubtle }]}
    accessibilityElementsHidden importantForAccessibility="no-hide-descendants">{children}</View>;
}

/** A marca do agente; `stateDot` é a cor da bolinha no canto. */
export function AgentTile({ agent, stateDot }: { agent?: string; stateDot?: string }) {
  const { theme, rt } = useUnistyles();
  const known = !!agent && hasProviderMark(agent);
  return <SuggestTile color={known ? providerColor(agent, rt.themeName !== 'light') : undefined}>
    {known ? <ProviderGlyph provider={agent} size={17} inline /> : <HangarMark size={17} color={theme.tokens.text.secondary} />}
    {stateDot ? <View style={[styles.stateDot, { backgroundColor: stateDot, borderColor: `rgb(${theme.tokens.glass.panelRgb.join(',')})` }]} /> : null}
  </SuggestTile>;
}

export function SuggestRow({ tile, title, query, mono = false, subtitle, trailing, onPress, label, hint }: {
  tile: ReactNode; title: string; query: string; mono?: boolean; subtitle?: ReactNode; trailing?: ReactNode;
  onPress: () => void; label: string; hint?: string;
}) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} style={({ pressed }) => [styles.row, pressed && { backgroundColor: theme.tokens.bg.hover }]}
      accessibilityRole="button" accessibilityLabel={label} accessibilityHint={hint}>
      {tile}
      <View style={styles.rowBody}>
        <Text style={[styles.title, mono && { fontFamily: theme.base.fontMono }, { color: theme.tokens.text.primary }]} numberOfLines={1}>
          <Highlighted text={title} query={query} />
        </Text>
        {subtitle ? <Text style={[styles.subtitle, { color: theme.tokens.text.muted }]} numberOfLines={1}>{subtitle}</Text> : null}
      </View>
      {trailing}
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  card: { flexShrink: 1, borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous' },
  scroll: { flexGrow: 0, flexShrink: 1, borderRadius: theme.base.radius.lg },
  content: { padding: theme.base.space[1], gap: theme.base.space[0.5] },
  heading: {
    fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium,
    paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[1.5], paddingBottom: theme.base.space[0.5],
  },
  row: {
    minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1],
  },
  rowBody: { flex: 1, minWidth: 0 },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  subtitle: { fontSize: theme.base.text.xs },
  tile: { width: 30, height: 30, borderRadius: theme.base.radius.sm, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  stateDot: { position: 'absolute', right: -4, bottom: -4, width: 12, height: 12, borderRadius: theme.base.radius.full, borderWidth: 2 },
}));
