import { useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useSettingsColors } from '../config/colors';
import { superficie } from '../../theme/superficie';
import { haptic } from '../../ui/haptics';
import { HELP_ANSWERS } from './helpAnswers';
import * as m from '@hangar/core/src/paraglide/messages';

/** Perguntas prontas, respondidas no aparelho; o que foi tocado vive só enquanto a tela está aberta. */
export function HelpChat() {
  const c = useSettingsColors();
  const [asked, setAsked] = useState<string[]>([]);
  const answered = asked.flatMap((id) => HELP_ANSWERS.filter((item) => item.id === id));
  const left = HELP_ANSWERS.filter((item) => !asked.includes(item.id));
  return <View style={styles.chat}>
    <Text style={[styles.scope, { color: c.muted }]}>{m.help_scope()}</Text>
    <Text style={[styles.text, { color: c.text }]}>{m.help_greeting()}</Text>
    {answered.map((item) => <View key={item.id} style={styles.pair}>
      <View style={styles.mine}><Text style={[styles.text, { color: c.text }]}>{item.question()}</Text></View>
      <Text selectable accessibilityLiveRegion="polite" style={[styles.text, { color: c.text }]}>{item.answer()}</Text>
    </View>)}
    <View style={styles.suggestions}>
      {left.map((item) => <Pressable key={item.id} accessibilityRole="button" accessibilityLabel={item.question()}
        style={[styles.suggestion, { borderColor: c.borderStrong }]} onPress={() => { haptic.selection(); setAsked([...asked, item.id]); }}>
        <Text style={[styles.suggestionText, { color: c.text }]}>{item.question()}</Text>
      </Pressable>)}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  chat: { gap: theme.base.space[3] },
  scope: { fontSize: theme.base.text.xs },
  text: { ...theme.type.body },
  pair: { gap: theme.base.space[3] },
  mine: { alignSelf: 'flex-end', maxWidth: '82%', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderRadius: theme.base.radius.md,
    backgroundColor: superficie(theme, 0.8) },
  suggestions: { gap: theme.base.space[2] },
  suggestion: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.md },
  suggestionText: { fontSize: theme.base.text.sm },
}));
