import { useState } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { MultilineInput } from '../../ui/MultilineInput';
import { Sheet } from '../../ui/Sheet';
import { superficie } from '../../theme/superficie';
import { nightOtherOptions } from './model';

/** Trocar a escolha: as outras opções da pergunta, ou uma resposta escrita. */
export function NightChangeSheet({ open, question, options, answer, changedTo, busy, error, onSend, onClose }: {
  open: boolean; question: string; options: readonly string[]; answer: string | null; changedTo: string | null;
  busy: boolean; error: string | null; onSend: (answer: string) => void; onClose: () => void;
}) {
  const { theme } = useUnistyles();
  const others = nightOtherOptions(options, answer, changedTo);
  // Sem outra opção na pergunta, só resta escrever.
  const [picked, setPicked] = useState<string | null>(null);
  const [writing, setWriting] = useState(others.length === 0);
  const [text, setText] = useState('');
  const chosen = writing ? text.trim() : picked !== null && others.includes(picked) ? picked : '';
  const row = (key: string, label: string, on: boolean, onPress: () => void) => (
    <Pressable key={key} onPress={() => { haptic.selection(); onPress(); }} style={[styles.option, on && { borderColor: theme.tokens.accent.base }]}
      accessibilityRole="radio" accessibilityLabel={label} accessibilityState={{ checked: on }}>
      <Text style={styles.optionText}>{label}</Text>
      {on ? <Icon name="Check" size={16} color={theme.tokens.accent.base} /> : null}
    </Pressable>
  );
  return (
    <Sheet open={open} sizes={['auto']} onDismiss={onClose}>
      <View style={styles.body}>
        <Text style={styles.title} accessibilityRole="header">{m.night_change_title()}</Text>
        <Text style={styles.question}>{question}</Text>
        {others.map((option, index) => row(`${index}:${option}`, option, !writing && picked === option, () => { setWriting(false); setPicked(option); }))}
        {row('other', m.night_change_other(), writing, () => setWriting(true))}
        {writing ? <View style={[styles.field, { backgroundColor: superficie(theme, 0.8) }]}>
          <MultilineInput value={text} onChangeText={setText} placeholder={m.night_change_other()} accessibilityLabel={m.night_change_other()} />
        </View> : null}
        <Text style={styles.hint}>{m.night_change_hint()}</Text>
        {error ? <Text style={styles.error} accessibilityRole="alert">{error}</Text> : null}
        <Pressable style={[styles.primary, !chosen && { opacity: 0.5 }]} onPress={() => onSend(chosen)} disabled={!chosen || busy} accessibilityRole="button"
          accessibilityLabel={m.night_change_send()} accessibilityState={{ disabled: !chosen || busy, busy }}>
          {busy ? <ActivityIndicator color={theme.ink.onAccent} /> : <Text style={styles.primaryText}>{m.night_change_send()}</Text>}
        </Pressable>
        <Pressable style={styles.secondary} onPress={onClose} accessibilityRole="button">
          <Text style={styles.secondaryText}>{m.comum_cancelar()}</Text>
        </Pressable>
      </View>
    </Sheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  body: { paddingHorizontal: theme.base.space[5], paddingTop: theme.base.space[4], paddingBottom: theme.base.space[6], gap: theme.base.space[2] },
  title: { ...theme.type.heading, color: theme.tokens.text.primary },
  question: { ...theme.type.body, color: theme.tokens.text.secondary },
  option: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    borderWidth: 1, borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  optionText: { flex: 1, fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  field: { borderWidth: 1, borderColor: theme.tokens.border.subtle, borderRadius: theme.base.radius.md },
  hint: { ...theme.type.caption, color: theme.tokens.text.muted },
  error: { ...theme.type.caption, color: theme.tokens.status.warning },
  primary: { minHeight: 50, borderRadius: theme.base.radius.md, backgroundColor: theme.tokens.accent.base, alignItems: 'center', justifyContent: 'center', marginTop: theme.base.space[2] },
  primaryText: { ...theme.type.control, color: theme.ink.onAccent },
  secondary: { minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  secondaryText: { ...theme.type.label, color: theme.tokens.accent.base },
}));
