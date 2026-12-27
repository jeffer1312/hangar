import { useCallback, useEffect, useState } from 'react';
import { Pressable, ScrollView, Text, TextInput, View, type KeyboardTypeOptions } from 'react-native';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Sheet } from '../../ui/Sheet';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { usePalette } from '../assistant/AssistantPageParts';
import { Group, Pill } from './pageParts';

/**
 * Folha que só monta quando abre: `close` pede para fechar (anima) e `gone`, chamado pela folha ao terminar de sair, desmonta.
 */
export function useSheet<T>() {
  const [state, setState] = useState<{ value: T; open: boolean } | null>(null);
  const show = useCallback((value: T) => setState({ value, open: true }), []);
  const close = useCallback(() => setState((s) => (s ? { ...s, open: false } : s)), []);
  const gone = useCallback(() => setState(null), []);
  return { value: state?.value ?? null, open: !!state?.open, show, close, gone };
}

/** `section`: opções seguidas com o mesmo título ficam juntas embaixo dele, e a folha passa a rolar. `again`: a já escolhida
 *  também responde ao toque. */
export type Choice = { id: string; title: string; subtitle?: string; section?: string; selected: boolean; disabled?: boolean; again?: boolean };

/** Folha de escolha do mock (Modelo, Máquina que sonha): título e a lista com ✓ na escolhida. Escolher fecha. */
export function ChoiceSheet({ open, title, options, onPick, onClose, onGone }: {
  open: boolean; title: string; options: readonly Choice[]; onPick: (id: string) => void; onClose: () => void; onGone: () => void;
}) {
  const p = usePalette();
  const sections = [...new Set(options.map((o) => o.section))];
  const body = (
    <View style={styles.body}>
      <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{title}</Text>
      {sections.map((section) => (
        <View key={section ?? ''} style={styles.section}>
          {section ? <Text style={[styles.hint, { color: p.sub }]}>{section}</Text> : null}
          <Group>
            {options.filter((o) => o.section === section).map((o) => (
              <Pressable key={o.id} disabled={o.disabled} accessibilityRole="radio" accessibilityLabel={o.title} accessibilityHint={o.subtitle}
                accessibilityState={{ checked: o.selected, disabled: !!o.disabled }}
                onPress={() => { haptic.selection(); onClose(); if (!o.selected || o.again) onPick(o.id); }}
                style={({ pressed }) => [styles.row, pressed && { backgroundColor: p.s2 }, o.disabled && styles.disabled]}>
                <View style={styles.texts}>
                  <Text style={[styles.rt, { color: p.ink }]}>{o.title}</Text>
                  {o.subtitle ? <Text style={[styles.rd, { color: p.sub }]}>{o.subtitle}</Text> : null}
                </View>
                {o.selected ? <Icon name="Check" size={17} color={p.acc2} /> : null}
              </Pressable>
            ))}
          </Group>
        </View>
      ))}
    </View>
  );
  const scrolls = sections.length > 1;
  return (
    <Sheet open={open} onDismiss={onGone} sizes={scrolls ? ['medium', 'large'] : undefined} scrollable={scrolls}>
      {scrolls ? <ScrollView nestedScrollEnabled>{body}</ScrollView> : body}
    </Sheet>
  );
}

/** Folha com um campo (Horário, tetos, chave antiga). Salvar só fecha quando o servidor aceitou. */
export function InputSheet({ open, title, hint, value, placeholder, keyboardType, secure, onSave, onClose, onGone }: {
  open: boolean; title: string; hint?: string; value: string; placeholder?: string; keyboardType?: KeyboardTypeOptions; secure?: boolean;
  onSave: (text: string) => Promise<boolean> | boolean; onClose: () => void; onGone: () => void;
}) {
  const p = usePalette();
  const [text, setText] = useState(value);
  const [saving, setSaving] = useState(false);
  useEffect(() => { if (open) setText(value); }, [open, value]);
  const save = async () => {
    setSaving(true);
    try { if (await onSave(text)) onClose(); } finally { setSaving(false); }
  };
  return (
    <Sheet open={open} onDismiss={onGone}>
      <KeyboardAvoidingView behavior="padding" automaticOffset>
        <View style={styles.body}>
          <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{title}</Text>
          {hint ? <ScrollView style={styles.hintBox} nestedScrollEnabled keyboardShouldPersistTaps="handled">
            <Text style={[styles.hint, { color: p.sub }]}>{hint}</Text>
          </ScrollView> : null}
          <TextInput value={text} onChangeText={setText} placeholder={placeholder} placeholderTextColor={p.ter} keyboardType={keyboardType}
            secureTextEntry={secure} autoCapitalize="none" autoCorrect={false} autoFocus returnKeyType="done" onSubmitEditing={() => void save()}
            accessibilityLabel={title} style={[styles.input, { backgroundColor: p.s2, color: p.ink }]} />
          <View style={styles.buttons}>
            <Pill label={m.comum_cancelar()} onPress={onClose} />
            <Pill label={m.mobile_memory_save()} primary disabled={saving} onPress={() => void save()} />
          </View>
        </View>
      </KeyboardAvoidingView>
    </Sheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  body: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[8], gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, marginHorizontal: theme.base.space[0.5], marginBottom: theme.base.space[1] },
  section: { gap: theme.base.space[1.5] },
  /** Texto longo rola aqui: o campo e os botões continuam na tela com o teclado aberto. */
  hintBox: { maxHeight: 180, flexGrow: 0 },
  hint: { fontSize: theme.base.text.xs, lineHeight: 18, marginHorizontal: theme.base.space[0.5] },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 48, paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[3] },
  texts: { flex: 1, minWidth: 0 },
  rt: { fontSize: theme.base.text.sm },
  rd: { fontSize: theme.base.text.xs, marginTop: 1 },
  input: { minHeight: 44, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], fontSize: theme.base.text.sm },
  buttons: { flexDirection: 'row', gap: theme.base.space[2], marginTop: theme.base.space[2] },
  disabled: { opacity: 0.45 },
}));
