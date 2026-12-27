import type { ReactNode } from 'react';
import { ScrollView } from 'react-native';
import Animated, { Easing, FadeInDown, FadeOutDown, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';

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

const styles = StyleSheet.create((theme) => ({
  card: { flexShrink: 1, borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous' },
  scroll: { flexGrow: 0, flexShrink: 1, borderRadius: theme.base.radius.lg },
  content: { padding: theme.base.space[1], gap: theme.base.space[0.5] },
}));
