import { useState } from 'react';
import { Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { superficie } from '../../theme/superficie';
import { DemoButton } from './parts';
import * as m from '@hangar/core/src/paraglide/messages';

/**
 * Fim da conversa de exemplo, sem pergunta aberta. `replyId`: a última mensagem é a resposta a um texto digitado, e aí o
 * cartão não repete a frase dela.
 */
export function DemoCard({ working, replyId }: { working: boolean; replyId: string | null }) {
  const router = useRouter();
  const { theme } = useUnistyles();
  const [closed, setClosed] = useState<string | null>(null);
  const typed = replyId !== null && replyId !== closed;
  if (working && replyId !== null && !typed) return null;
  const example = working || typed;
  return <View style={[styles.card, { backgroundColor: superficie(theme), borderColor: example ? theme.tokens.border.default : theme.tokens.accent.base }]}>
    <Text accessibilityRole="header" style={styles.title}>{example ? m.demo_example_title() : m.demo_done_title()}</Text>
    {typed ? null : <Text style={styles.body}>{example ? m.demo_example_body() : m.demo_done_body()}</Text>}
    <DemoButton kind="primary" label={m.demo_see_install()} onPress={() => router.push('/install' as never)} />
    <DemoButton kind={example ? 'outline' : 'link'} label={example ? m.demo_ask_help() : m.demo_question()} onPress={() => router.push('/help' as never)} />
    {typed ? <DemoButton kind="link" label={m.demo_back()} onPress={() => setClosed(replyId)} /> : null}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  card: { gap: theme.base.space[3], padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  body: { fontSize: theme.base.text.sm, lineHeight: 21, color: theme.tokens.text.secondary },
}));
