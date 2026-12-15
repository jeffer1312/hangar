import { Pressable, Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { openCardsTotal, useAssistantLive } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

/** ✦ da barra da inicial, ao lado do ícone do Status: abre o Assistente com a contagem de cartões abertos. */
export function AssistantButton() {
  const router = useRouter();
  const { theme } = useUnistyles();
  const open = useAssistantLive((s) => openCardsTotal(s.byServer));
  return (
    <Pressable onPress={() => { haptic.selection(); router.push('/assistant' as never); }} style={styles.button} hitSlop={4}
      accessibilityRole="button" accessibilityLabel={m.assistant_title()}
      accessibilityValue={open ? { text: m.assistant_open_cards({ count: open }) } : undefined}>
      <Icon name="Sparkles" size={20} color={open ? theme.tokens.accent.base : theme.tokens.text.secondary} />
      {open ? <View style={styles.badge}><Text style={styles.count} maxFontSizeMultiplier={1.3}>{open}</Text></View> : null}
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  button: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  badge: { position: 'absolute', top: theme.base.space[1], right: 0, minWidth: 18, minHeight: 18, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[1], alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.accent.base },
  count: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, color: theme.ink.onAccent, fontVariant: ['tabular-nums'] },
}));
