import { Pressable, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useSettingsColors } from '../config/colors';

/** Abas só de texto (home_usage do Rust): a escolhida ganha o fundo suave de destaque. */
export function TextTabs<T extends string>({ options, value, onChange, label }: {
  options: ReadonlyArray<{ v: T; label: string }>; value: T; onChange: (v: T) => void; label: string;
}) {
  const c = useSettingsColors();
  return (
    <View style={styles.textTabs} accessibilityRole="tablist" accessibilityLabel={label}>
      {options.map((o) => {
        const on = o.v === value;
        return (
          <Pressable key={o.v} onPress={() => onChange(o.v)} hitSlop={6} accessibilityRole="tab" accessibilityState={{ selected: on }}
            style={[styles.textTab, on && { backgroundColor: c.accentDim }]}>
            <Text style={[styles.textTabLabel, { color: on ? c.text : c.muted, fontWeight: on ? '500' : '400' }]}>{o.label}</Text>
          </Pressable>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  textTabs: { flexDirection: 'row', gap: theme.base.space[0.5] },
  textTab: { height: 28, paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm, justifyContent: 'center' },
  textTabLabel: { fontSize: theme.base.text.sm },
}));
