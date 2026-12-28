import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { ConnectMark } from '../connect/ConnectHero';
import * as m from '@hangar/core/src/paraglide/messages';

/** Topo da entrada: a marca, o título e a frase da etapa. */
export function LoginHeader({ markSize = 64, title = m.login_hangar_title(), subtitle = m.login_hangar_subtitle() }: {
  markSize?: number; title?: string; subtitle?: string;
}) {
  return <View style={styles.header}>
    <ConnectMark size={markSize} />
    <Text accessibilityRole="header" style={styles.title}>{title}</Text>
    <Text style={styles.subtitle}>{subtitle}</Text>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  header: { alignItems: 'center', gap: theme.base.space[2] },
  title: { ...theme.type.title, color: theme.tokens.text.primary, textAlign: 'center' },
  subtitle: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted, textAlign: 'center', lineHeight: 21 },
}));
