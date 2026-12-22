import { useEffect, useState } from 'react';
import { Text, View } from 'react-native';
import { useIsFocused, useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { getZap, zapView, type Server, type ZapView } from '@hangar/core';
import { agentStateWord, useToneColor, type Tone } from '../config/AgentNumber';
import { useZapStore } from '../config/zapStore';
import { useServers } from '../../stores/servers';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { Tap, usePalette } from './AssistantPageParts';
import * as m from '@hangar/core/src/paraglide/messages';

const TONE: Partial<Record<ZapView, Tone>> = { connected: 'success', paused: 'warning', pairing: 'warning', no_account: 'warning', unreachable: 'error' };

/** "WhatsApp do agente: conectado ›": a configuração do número mora em Configurações › WhatsApp. */
export function WhatsappAgentRow({ server }: { server: Server }) {
  const p = usePalette();
  const router = useRouter();
  const focused = useIsFocused();
  const toneColor = useToneColor();
  // `undefined`: lendo; `null`: servidor sem o zap (404) ou sem pacote, a linha some; `'unknown'`: a leitura falhou.
  const [view, setView] = useState<ZapView | null | 'unknown' | undefined>(undefined);
  useEffect(() => {
    if (!focused) return;
    let live = true;
    getZap(server)
      .then((z) => { if (live) setView(zapView(z)); })
      .catch((e: unknown) => { if (live) setView((e as { status?: unknown } | null)?.status === 404 ? null : 'unknown'); });
    return () => { live = false; };
  }, [server, focused]);
  if (view === undefined || view === null || view === 'unsupported') return null;
  const known = view === 'unknown' ? null : view;
  const label = known ? m.assistant_whatsapp_agent_line({ state: agentStateWord(known) }) : m.assistant_whatsapp_agent_title();
  const open = () => {
    haptic.selection();
    useZapStore.getState().select(server, 'agent');
    if (useServers.getState().activeId !== server.id) useServers.getState().setActive(server.id);
    router.push('/config/whatsapp' as never);
  };
  return <Tap onPress={open} label={label} scale={0.98} style={[styles.row, { backgroundColor: p.s2, borderColor: p.line }]}>
    <Icon name="MessageCircle" size={18} color={p.ink} />
    {known && TONE[known] ? <View style={[styles.dot, { backgroundColor: toneColor(TONE[known] as Tone) }]} /> : null}
    <Text style={[styles.text, { color: p.ink }]} numberOfLines={1}>{label}</Text>
    <Icon name="ChevronRight" size={16} color={p.sub} />
  </Tap>;
}

const styles = StyleSheet.create((theme) => ({
  // 44 pt: alvo de toque mínimo.
  row: {
    minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.lg,
    paddingHorizontal: theme.base.space[4],
  },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  text: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
}));
