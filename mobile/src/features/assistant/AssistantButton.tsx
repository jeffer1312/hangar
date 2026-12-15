import { useEffect } from 'react';
import { Pressable, Text } from 'react-native';
import Animated from 'react-native-reanimated';
import { useIsFocused, useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { haptic } from '../../ui/haptics';
import { AssistantMark, usePopStyle } from './AssistantMark';
import { useServers } from '../../stores/servers';
import { openCardsTotal, refreshAssistantBeta, useAssistantBeta, useAssistantLive } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

/** Marca viva da barra da inicial, ao lado do ícone do Status: abre o Assistente com a contagem de cartões abertos. Só
 * aparece com o Assistente (Beta) ligado na máquina dele. */
export function AssistantButton() {
  const router = useRouter();
  const { theme } = useUnistyles();
  // Coberta por outra tela, a inicial não anima.
  const focused = useIsFocused();
  const open = useAssistantLive((s) => openCardsTotal(s.byServer));
  const pop = usePopStyle(open, focused);
  const servers = useServers((s) => s.servers);
  const activeId = useServers((s) => s.activeId);
  const beta = useAssistantBeta((s) => s.beta);
  useEffect(() => { void refreshAssistantBeta(servers, activeId); }, [servers, activeId]);
  if (!beta) return null;
  return (
    <Pressable onPress={() => { haptic.selection(); router.push('/assistant' as never); }} style={styles.button} hitSlop={4}
      accessibilityRole="button" accessibilityLabel={m.assistant_title()}
      accessibilityValue={open ? { text: m.assistant_open_cards({ count: open }) } : undefined}>
      <AssistantMark size={22} color={open ? theme.tokens.accent.base : theme.tokens.text.secondary} active={focused} pulse={open} />
      {open ? <Animated.View style={[styles.badge, pop]}><Text style={styles.count} maxFontSizeMultiplier={1.3}>{open}</Text></Animated.View> : null}
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  button: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  badge: { position: 'absolute', top: theme.base.space[1], right: 0, minWidth: 18, minHeight: 18, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[1], alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.accent.base },
  count: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, color: theme.ink.onAccent, fontVariant: ['tabular-nums'] },
}));
