import { Pressable, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useTourAnchor } from '../../features/tour/TourAnchor';
import * as m from '@hangar/core/src/paraglide/messages';

/** O cartão da apresentação, também na miniatura da novidade; sem `onOpen`, só o título. */
export function DeckCard({ title, detail, onOpen, tour = false }: { title: string; detail: string; onOpen?: () => void; tour?: boolean }) {
  const anchor = useTourAnchor(tour ? 'presentation-open' : null);
  return (
    <View style={styles.card}>
      <Text style={styles.title} selectable>{title}</Text>
      {detail ? <Text style={styles.detail}>{detail}</Text> : null}
      {onOpen ? (
        <Pressable ref={anchor.ref} onLayout={anchor.onLayout} style={styles.button} accessibilityRole="button" onPress={onOpen}>
          <Text style={styles.buttonText}>{m.page_presentation_open()}</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  card: {
    marginVertical: theme.base.space[2], padding: theme.base.space[4], gap: theme.base.space[1], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.subtle, backgroundColor: theme.tokens.bg.surface,
  },
  detail: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  button: {
    minHeight: 44, marginTop: theme.base.space[2], alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.sm, borderCurve: 'continuous',
    backgroundColor: theme.tokens.accent.base,
  },
  buttonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.inverse },
}));
