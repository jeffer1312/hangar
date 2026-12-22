import { useEffect } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated from 'react-native-reanimated';
import { useIsFocused, useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { haptic } from '../../ui/haptics';
import { useTourAnchor } from '../tour/TourAnchor';
import { AssistantMark, usePopStyle } from './AssistantMark';
import { useServers } from '../../stores/servers';
import { ownerUnseenCards, refreshAssistantBeta, useAssistantBeta, useAssistantLive } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

/** Marca viva da barra da inicial, ao lado do ícone do Status: abre o Assistente com a contagem do que ainda não foi visto. Só
 * aparece com o Assistente (Beta) ligado na máquina dele. */
export function AssistantButton() {
  const router = useRouter();
  // Coberta por outra tela, a inicial não anima.
  const focused = useIsFocused();
  const owner = useAssistantBeta((s) => s.owner);
  const open = useAssistantLive((s) => ownerUnseenCards(s.byServer, owner));
  // Só o que muda a descoberta: trocar o array por outro igual não pergunta às máquinas de novo.
  const machines = useServers((s) => s.servers.map((x) => [x.id, x.disabled, x.invite, x.ephemeral, x.removed].join(':')).join('|'));
  const activeId = useServers((s) => s.activeId);
  const beta = useAssistantBeta((s) => s.beta);
  const anchor = useTourAnchor('home-assistant');
  useEffect(() => { void refreshAssistantBeta(useServers.getState().servers, activeId); }, [machines, activeId]);
  if (!beta) return null;
  return (
    <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false}>
      <Pressable onPress={() => { haptic.selection(); router.push('/assistant' as never); }} hitSlop={4}
        accessibilityRole="button" accessibilityLabel={m.assistant_title()}
        accessibilityValue={open ? { text: open === 1 ? m.assistant_unseen_one() : m.assistant_unseen({ count: open }) } : undefined}>
        <AssistantButtonFace open={open} active={focused} />
      </Pressable>
    </View>
  );
}

/** O desenho do botão: a marca viva e o número do que ainda não foi visto, que pulsa quando sobe. A novidade usa o mesmo. */
export function AssistantButtonFace({ open, active, running = false }: { open: number; active: boolean; running?: boolean }) {
  const { theme } = useUnistyles();
  const pop = usePopStyle(open, active);
  return (
    <View style={styles.button}>
      <AssistantMark size={22} color={open ? theme.tokens.accent.base : theme.tokens.text.secondary} active={active} pulse={open} running={running} />
      {open ? <Animated.View style={[styles.badge, pop]}><Text style={styles.count} maxFontSizeMultiplier={1.3}>{open}</Text></Animated.View> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  button: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  badge: { position: 'absolute', top: theme.base.space[1], right: 0, minWidth: 18, minHeight: 18, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[1], alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.accent.base },
  count: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, color: theme.ink.onAccent, fontVariant: ['tabular-nums'] },
}));
