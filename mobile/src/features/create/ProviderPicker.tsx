import { Pressable, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { providerName, SESSION_PROVIDERS } from '@hangar/core';
import type { Provider } from '@hangar/core';
import { superficie } from '../../theme/superficie';

export function ProviderPicker({
  value,
  onChange,
  providers: PROVIDERS = SESSION_PROVIDERS,
}: {
  value: Provider;
  onChange: (p: Provider) => void;
  /** A criação de sessão oferece também o Antigravity e o OpenCode; a orquestração fica com os de sempre. */
  providers?: readonly Provider[];
}) {
  return (
    <View style={styles.grid} accessibilityRole="radiogroup">
      {PROVIDERS.map((p) => {
        const sel = value === p;
        return (
          <Pressable
            key={p}
            onPress={() => onChange(p)}
            style={[styles.tile, sel && styles.tileOn]}
            accessibilityRole="button"
            accessibilityState={{ selected: sel }}
            accessibilityLabel={providerName(p)}
          >
            <Text style={[styles.txt, sel && styles.txtOn]}>{providerName(p)}</Text>
          </Pressable>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  grid: {
    flexDirection: 'row',
    flexWrap: 'wrap',
    gap: theme.base.space[2],
  },
  tile: {
    minWidth: 104,
    flexGrow: 1,
    flexBasis: '22%',
    height: 44,
    justifyContent: 'center',
    alignItems: 'center',
    borderRadius: theme.base.radius.md,
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: superficie(theme),
  },
  tileOn: {
    borderColor: theme.tokens.accent.base,
    backgroundColor: theme.tokens.accent.dim,
  },
  txt: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.medium,
    color: theme.tokens.text.secondary,
  },
  txtOn: { color: theme.tokens.text.primary },
}));