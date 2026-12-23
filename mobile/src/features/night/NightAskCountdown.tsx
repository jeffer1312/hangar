import { useEffect } from 'react';
import { Text, View, type StyleProp, type ViewStyle } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { nightCountdown } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useNow } from '../../ui/useNow';
import { useSettingsColors, withAlpha } from '../config/colors';
import { nightDeadline } from './model';
import { refreshNight, useNight } from './store';

/** A pergunta aberta desta sessão tem prazo no modo noite. */
export const useNightAsk = (serverId: string, name: string) => useNight((s) => nightDeadline(s.machines, serverId, name) !== null);

/** Quanto falta para a pergunta seguir sem o dono; fora do modo noite não desenha nada. */
export function NightAskCountdown({ serverId, name, style }: { serverId: string; name: string; style?: StyleProp<ViewStyle> }) {
  const c = useSettingsColors();
  const at = useNight((s) => nightDeadline(s.machines, serverId, name)?.at ?? null);
  const recommended = useNight((s) => nightDeadline(s.machines, serverId, name)?.recommended === true);
  const now = useNow(at !== null);
  // A pergunta acabou de abrir: o prazo dela ainda não está na última leitura.
  const on = useNight((s) => s.machines.some((machine) => machine.serverId === serverId && machine.view?.on));
  useEffect(() => { if (on) void refreshNight(); }, [on, serverId, name]);
  if (at === null) return null;
  const time = nightCountdown(at - now / 1000);
  return (
    <View style={[styles.box, { backgroundColor: c.accentDim, borderColor: withAlpha(c.accent, 0.35) }, style]}>
      <Text style={[styles.title, { color: c.accentText }]}>{recommended ? m.night_ask_recommended({ time }) : m.night_ask_decide({ time })}</Text>
      <Text style={[styles.hint, { color: c.muted }]}>{m.night_ask_hint()}</Text>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  box: { borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    gap: theme.base.space[0.5] },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] },
  hint: { fontSize: theme.base.text.xs },
}));
