import { Pressable, Text } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';

// Um trecho inteiro é UMA linha da lista virtualizada: abrir 300 linhas de uma vez monta 300 views
// num único item. Mostra as primeiras e deixa o resto atrás de um toque.
export const LINES_SHOWN = 40;

export function MoreLines({ label, onPress }: { label: string; onPress: () => void }) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} style={({ pressed }) => [styles.button, pressed && { backgroundColor: theme.tokens.bg.hover }]} accessibilityRole="button">
      <Text style={[styles.text, { color: theme.tokens.text.secondary }]}>{label}</Text>
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  button: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
  text: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
}));
