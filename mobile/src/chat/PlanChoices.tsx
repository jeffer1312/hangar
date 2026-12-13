import { useState } from 'react';
import { Pressable, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { planChoiceKey, type PlanChoiceKey } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../ui/Icon';
import { QuestionText } from './QuestionText';
import { SelectionPressable } from './SelectionPressable';

const labels: Record<PlanChoiceKey, () => string> = {
  approve: () => m.native_plan_review_approve(),
  bypass: () => m.native_plan_review_bypass(),
  auto_mode: () => m.native_plan_review_auto_mode(),
  manual: () => m.native_plan_review_manual(),
  auto: () => m.native_plan_review_auto(),
  changes: () => m.native_plan_review_changes(),
  keep: () => m.native_plan_review_keep(),
};

interface Props {
  options: string[];
  busy: boolean;
  error: string;
  onLinkError: (message: string) => void;
  onSelect: (option: number, text?: string) => void;
  onCancel: () => void;
}

export function PlanChoices({ options, busy, error, onLinkError, onSelect, onCancel }: Props) {
  const { theme } = useUnistyles();
  // O pai remonta pelo ID do pedido. Voltar à decisão não descarta o que já foi escrito.
  const [editing, setEditing] = useState<number | null>(null);
  const [draft, setDraft] = useState('');
  const text = draft.trim();
  // A ordem visual pode mudar, mas /select sempre usa a posição no menu original.
  const choices = options.map((raw, index) => {
    const key = planChoiceKey(raw);
    return { raw, key, label: key ? labels[key]() : raw, option: index + 1 };
  });
  const keep = choices.find(choice => choice.key === 'keep');
  const compact = choices.length === 3 && keep && choices.some(c => c.key === 'approve') && choices.some(c => c.key === 'changes');
  const active = editing !== null && choices.some(c => c.option === editing && c.key === 'changes');

  return (
    <View>
      {active ? (
        <>
          <View style={styles.row}>
            <Text style={styles.editorTitle}>{m.native_plan_review_changes()}</Text>
            <Pressable accessibilityRole="button" disabled={busy} onPress={() => setEditing(null)} style={styles.link}>
              <Text style={styles.linkText}>{m.comum_voltar()}</Text>
            </Pressable>
          </View>
          <View style={styles.editor}>
            <TextInput
              value={draft} onChangeText={setDraft} multiline autoFocus editable={!busy}
              placeholder={m.native_plan_review_changes_placeholder()}
              placeholderTextColor={theme.tokens.text.secondary}
              accessibilityLabel={m.native_plan_review_changes_placeholder()}
              style={styles.input}
            />
            <Pressable
              accessibilityRole="button" accessibilityLabel={m.native_send()}
              accessibilityState={{ disabled: busy || !text, busy }}
              disabled={busy || !text} onPress={() => onSelect(editing, text)}
              style={styles.sendTarget}
            >
              <View style={[styles.send, (busy || !text) && styles.disabled]}>
                <Icon name="ArrowUp" size={20} color={theme.tokens.text.inverse} />
              </View>
            </Pressable>
          </View>
        </>
      ) : (
        <View style={compact ? styles.pair : styles.stack}>
          {choices.map(({ raw, key, label, option }) => {
            if (key === 'keep') return null;
            const primary = key === 'approve';
            return (
              <SelectionPressable key={option} accessibilityRole="button" accessibilityLabel={key ? label : undefined}
                accessibilityHint={key && !compact && key !== 'changes' ? raw : undefined}
                disabled={busy} accessibilityState={{ disabled: busy, busy }}
                onPress={() => key === 'changes' ? setEditing(option) : onSelect(option)}
                style={({ pressed }) => [styles.choice, compact && styles.paired, primary && styles.primary, (pressed || busy) && styles.disabled]}
              >
                {primary ? <Icon name="Check" size={17} color={theme.tokens.text.inverse} /> : null}
                {key === 'changes' ? <Icon name="Pencil" size={16} color={theme.tokens.text.primary} /> : null}
                <QuestionText style={[styles.label, primary && styles.primaryLabel]} onLinkError={onLinkError}>{label}</QuestionText>
              </SelectionPressable>
            );
          })}
        </View>
      )}
      {error ? (
        <View style={styles.warning} accessibilityRole="alert">
          <Icon name="CircleAlert" size={16} color={theme.tokens.status.warning} />
          <Text style={styles.warningText}>{error.replace(/^\d{3}:\s*/, '')}</Text>
        </View>
      ) : null}
      <View style={styles.row}>
        {keep ? (
          <SelectionPressable accessibilityRole="button" accessibilityLabel={keep.label} disabled={busy}
            style={styles.link} onPress={() => onSelect(keep.option)}>
            <QuestionText style={styles.linkText}>{keep.label}</QuestionText>
          </SelectionPressable>
        ) : null}
        <Pressable accessibilityRole="button" disabled={busy} onPress={onCancel} style={styles.link}>
          <Text style={styles.cancel}>{m.comum_cancelar()}</Text>
        </Pressable>
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  pair: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  stack: { gap: theme.base.space[2] },
  paired: { flexGrow: 1, flexBasis: 'auto' },
  choice: {
    minHeight: 44, flexDirection: 'row', alignItems: 'center', justifyContent: 'center',
    gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.md, backgroundColor: theme.tokens.fillSubtle,
  },
  primary: { backgroundColor: theme.tokens.accent.base },
  label: { ...theme.type.control, color: theme.tokens.text.primary, textAlign: 'center', flexShrink: 1 },
  primaryLabel: { color: theme.tokens.text.inverse },
  row: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  link: { minHeight: 44, minWidth: 44, justifyContent: 'center', alignItems: 'center', flexShrink: 1 },
  linkText: { ...theme.type.label, color: theme.tokens.text.primary },
  cancel: { ...theme.type.label, color: theme.tokens.text.secondary },
  editorTitle: { ...theme.type.control, color: theme.tokens.text.primary, flexShrink: 1 },
  editor: {
    flexDirection: 'row', alignItems: 'flex-end', backgroundColor: theme.tokens.fillSubtle,
    borderRadius: theme.base.radius.md, borderWidth: 1, borderColor: theme.tokens.border.default,
  },
  input: {
    ...theme.type.body, color: theme.tokens.text.primary, flex: 1, minHeight: 72, maxHeight: 144,
    padding: theme.base.space[3], paddingRight: 0, textAlignVertical: 'top',
  },
  sendTarget: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  send: { width: 32, height: 32, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.accent.base, alignItems: 'center', justifyContent: 'center' },
  disabled: { opacity: 0.5 },
  warning: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[1.5], marginTop: theme.base.space[2] },
  warningText: { ...theme.type.meta, color: theme.tokens.text.secondary, flex: 1 },
}));
