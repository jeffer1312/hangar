import { useEffect, useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Sheet } from '../ui/Sheet';
import { MultilineInput } from '../ui/MultilineInput';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../theme/superficie';

// Folha de editar a descrição da sessão, no mesmo molde da de renomear. Vazio apaga, por isso
// confirmar só depende de o texto ter mudado.
export function DescriptionSheet({ open, current, busy = false, onSave, onClose }: {
  open: boolean;
  current: string;
  busy?: boolean;
  onSave: (text: string) => void;
  onClose: () => void;
}) {
  const { theme } = useUnistyles();
  const [value, setValue] = useState(current);
  // Só ao abrir: a descrição mudando por fora (agente, ppc) não apaga o que a pessoa está digitando.
  const currentRef = useRef(current);
  currentRef.current = current;
  useEffect(() => { if (open) setValue(currentRef.current); }, [open]);
  const changed = value.trim() !== current.trim();
  const save = () => { if (changed && !busy) onSave(value); };

  return (
    <Sheet open={open} sizes={['auto']} onDismiss={onClose}>
      <View style={styles.inner}>
        <Text style={[styles.title, { color: theme.tokens.text.primary }]}>{m.session_description_aria()}</Text>
        <View style={[styles.field, { backgroundColor: superficie(theme, 0.8), borderColor: theme.tokens.border.subtle }]}>
          <MultilineInput
            multiline={false}
            value={value}
            onChangeText={setValue}
            placeholder={m.session_description_add()}
            accessibilityLabel={m.session_description_aria()}
            returnKeyType="done"
            onSubmitEditing={save}
          />
        </View>
        <View style={styles.buttons}>
          <Pressable onPress={onClose} style={styles.button} accessibilityRole="button">
            <Text style={{ color: theme.tokens.text.secondary }}>{m.comum_cancelar()}</Text>
          </Pressable>
          <Pressable onPress={save} disabled={!changed || busy} style={styles.button} accessibilityRole="button"
                     accessibilityState={{ disabled: !changed || busy, busy }}>
            <Text style={{ color: changed && !busy ? theme.tokens.accent.base : theme.tokens.text.muted, fontWeight: theme.base.weight.semibold }}>
              {m.comum_confirmar()}
            </Text>
          </Pressable>
        </View>
      </View>
    </Sheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  inner: { padding: theme.base.space[4], gap: theme.base.space[3] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  field: { borderRadius: theme.base.radius.md, borderWidth: 1 },
  buttons: { flexDirection: 'row', justifyContent: 'flex-end', gap: theme.base.space[2] },
  button: { minHeight: 44, paddingHorizontal: theme.base.space[3], justifyContent: 'center' },
}));
