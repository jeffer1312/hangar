import { useCallback, useRef, type ReactNode } from 'react';
import { Animated, Pressable, Switch, Text, View } from 'react-native';
import { useFocusEffect } from 'expo-router';
import { MenuView } from '@react-native-menu/menu';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors } from '../config/colors';

// Linhas da página Memória no mesmo desenho da `MachineRow`: nome à esquerda, valor atual à direita.

function Texts({ title, description, error, page }: { title: string; description?: string; error?: string; page?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={styles.texts}>
    <Text style={[page ? styles.pageLabel : styles.label, { color: c.text }]}>{title}</Text>
    {description ? <Text style={[styles.description, { color: c.muted }]}>{description}</Text> : null}
    {error ? <Text selectable style={[styles.description, { color: theme.tokens.status.error }]}>{error}</Text> : null}
  </View>;
}

/** Ponto que pisca enquanto algo trabalha; só anima com a tela em foco. */
export function Pulse({ size = 9 }: { size?: number }) {
  const c = useSettingsColors();
  const opacity = useRef(new Animated.Value(1)).current;
  useFocusEffect(useCallback(() => {
    const loop = Animated.loop(Animated.sequence([
      Animated.timing(opacity, { toValue: 0.25, duration: 600, useNativeDriver: true }),
      Animated.timing(opacity, { toValue: 1, duration: 600, useNativeDriver: true }),
    ]));
    loop.start();
    return () => loop.stop();
  }, [opacity]));
  return <Animated.View style={{ width: size, height: size, borderRadius: size / 2, backgroundColor: c.accent, opacity }} />;
}

/** O rótulo próprio da linha cala os textos de dentro: a falha precisa ir junto na dica. */
const hintOf = (description?: string, error?: string) => [description, error].filter(Boolean).join('\n') || undefined;

export function SwitchRow({ title, description, value, disabled, onChange }: {
  title: string; description?: string; value: boolean; disabled?: boolean; onChange: (value: boolean) => void;
}) {
  const c = useSettingsColors();
  return <View style={[styles.row, { borderTopColor: c.border }]}>
    <Texts title={title} description={description} />
    <Switch accessibilityLabel={title} accessibilityHint={description} value={value} disabled={disabled}
      onValueChange={(v) => { haptic.selection(); onChange(v); }} />
  </View>;
}

/** `subtitle` só aparece no menu do iOS; o Android mostra o título. */
export type PickerOption = { id: string; title: string; subtitle?: string; selected?: boolean; disabled?: boolean };
/**
 * Menu nativo preso à linha, como o seletor de servidor das Configurações. `page`: no desenho das linhas da página Memória
 * (texto menor, seta de abrir, sem divisória própria, que o grupo dela já desenha) e com `leading` no lugar do ícone.
 */
export function PickerRow({ title, value, description, error, options, disabled, onPick, page, leading }: {
  title: string; value: string; description?: string; error?: string; options: PickerOption[]; disabled?: boolean; onPick: (id: string) => void;
  page?: boolean; leading?: ReactNode;
}) {
  const c = useSettingsColors();
  return <MenuView title={title} actions={options.map((o) => ({ id: o.id, title: o.title, subtitle: o.subtitle, state: o.selected ? 'on' as const : 'off' as const, attributes: { disabled: !!o.disabled } }))}
    onPressAction={({ nativeEvent }) => { if (!disabled) onPick(nativeEvent.event); }}>
    <Pressable accessibilityRole="button" accessibilityLabel={title} accessibilityValue={{ text: value }} accessibilityHint={hintOf(description, error)}
      accessibilityState={{ disabled }} disabled={disabled}
      style={[page ? styles.pageRow : styles.row, { borderTopColor: c.border, opacity: disabled ? 0.5 : 1 }]}>
      {leading}
      <Texts title={title} description={description} error={error} page={page} />
      <Text style={[page ? styles.pageValue : styles.value, { color: c.muted }]} numberOfLines={1}>{value}</Text>
      <Icon name={page ? 'ChevronRight' : 'ChevronsUpDown'} size={page ? 17 : 15} color={c.faint} />
    </Pressable>
  </MenuView>;
}

export function TapRow({ title, description, leading, onPress }: {
  title: string; description?: string; leading?: ReactNode; onPress: () => void;
}) {
  const c = useSettingsColors();
  return <Pressable accessibilityRole="button" accessibilityLabel={title} accessibilityHint={hintOf(description)} onPress={onPress}
    style={({ pressed }) => [styles.row, { borderTopColor: c.border }, pressed && { backgroundColor: c.hover }]}>
    {leading ? <View style={styles.leading}>{leading}</View> : null}
    <Texts title={title} description={description} />
    <Icon name="ChevronRight" size={17} color={c.faint} />
  </Pressable>;
}

export function PlainRow({ title, description, error, leading }: { title: string; description?: string; error?: string; leading?: ReactNode }) {
  const c = useSettingsColors();
  return <View style={[styles.row, { borderTopColor: c.border }]}>
    {leading ? <View style={styles.leading}>{leading}</View> : null}
    <Texts title={title} description={description} error={error} />
  </View>;
}

/** Linha com um botão de texto à direita (Dispensar). */
export function ActionRow({ title, description, action, onAction, disabled }: {
  title: string; description?: string; action: string; onAction: () => void; disabled?: boolean;
}) {
  const c = useSettingsColors();
  return <View style={[styles.row, { borderTopColor: c.border }]}>
    <View style={styles.texts}>
      <Text selectable style={[styles.description, styles.body, { color: c.text }]}>{title}</Text>
      {description ? <Text selectable style={[styles.description, { color: c.muted }]}>{description}</Text> : null}
    </View>
    <Pressable accessibilityRole="button" accessibilityLabel={`${action}: ${title}`} accessibilityState={{ disabled }} disabled={disabled}
      onPress={onAction} style={[styles.button, { opacity: disabled ? 0.5 : 1 }]}>
      <Text style={[styles.label, { color: c.accentText }]}>{action}</Text>
    </Pressable>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  body: { fontSize: theme.base.text.sm },
  leading: { width: 20, alignItems: 'center' },
  button: { minWidth: 44, minHeight: 44, justifyContent: 'center', alignItems: 'flex-end' },
  row: { minHeight: 56, flexDirection: 'row', alignItems: 'center', paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3], gap: theme.base.space[3], borderTopWidth: 1 },
  texts: { flex: 1, minWidth: 0, gap: theme.base.space[1] },
  label: { fontSize: theme.base.text.base },
  pageLabel: { fontSize: theme.base.text.sm },
  pageRow: { minHeight: 48, flexDirection: 'row', alignItems: 'center', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[3], gap: theme.base.space[3] },
  pageValue: { fontSize: theme.base.text.sm, maxWidth: '45%', flexShrink: 1, textAlign: 'right' },
  description: { fontSize: theme.base.text.xs, lineHeight: 19 },
  value: { fontSize: theme.base.text.sm, maxWidth: '45%', flexShrink: 1, textAlign: 'right' },
}));
