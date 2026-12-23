import type { ComponentProps } from 'react';
import { View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { contextTone } from '@hangar/core';

type Theme = ReturnType<typeof useUnistyles>['theme'];

export function contextColor(theme: Theme, pct: number, compact: number | null | undefined, calm: string): string {
  return { full: theme.tokens.status.error, near: theme.tokens.status.warning, calm }[contextTone(pct, compact)];
}

// compact (%): risco onde o Claude compacta sozinho.
export function ContextBar({ pct, compact, style, ...rest }: { pct: number; compact?: number | null } & ComponentProps<typeof View>) {
  const { theme } = useUnistyles();
  return (
    <View {...rest} style={[styles.bar, style]}>
      <View style={[styles.fill, { width: `${Math.min(100, Math.max(0, pct))}%`, backgroundColor: contextColor(theme, pct, compact, theme.tokens.accent.base) }]} />
      {compact != null ? <View testID="context-compact-mark" style={[styles.mark, { left: `${compact}%` }]} /> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  bar: { height: 6, borderRadius: theme.base.radius.full, overflow: 'hidden' },
  fill: { height: '100%', minWidth: 2, borderRadius: theme.base.radius.full },
  mark: { position: 'absolute', top: 0, bottom: 0, width: 2, marginLeft: -1, backgroundColor: theme.tokens.text.primary },
}));
