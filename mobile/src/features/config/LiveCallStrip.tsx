import { useEffect, useState } from 'react';
import { Text, View } from 'react-native';
import Animated, { useAnimatedStyle } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { zapCallStrip, type ZapCall } from '@hangar/core';
import { Button } from './WhatsAppParts';
import { useSettingsColors, withAlpha } from './colors';
import { useLoop } from '../../ui/useLoop';
import * as m from '@hangar/core/src/paraglide/messages';

const DOT = 9;
const PULSE_MS = 1_600;
// O anel cresce 8 px em volta do ponto e some em 70% do ciclo, como no desenho aprovado.
const PULSE_GROW = 16 / DOT;
const PULSE_FADE = 0.7;

/** A faixa da ligação no ar, no cartão "Ligação"; sem ligação, nada. */
export function LiveCallStrip({ call, busy, onHangUp }: { call: ZapCall | null | undefined; busy: boolean; onHangUp: () => void }) {
  return call ? <Strip call={call} busy={busy} onHangUp={onHangUp} /> : null;
}

function Strip({ call, busy, onHangUp }: { call: ZapCall; busy: boolean; onHangUp: () => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const green = theme.tokens.status.success;
  // O servidor manda só o início: o relógio anda aqui, sem esperar a próxima leitura.
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    setNow(Date.now());
    const t = setInterval(() => setNow(Date.now()), 1_000);
    return () => clearInterval(t);
  }, [call.started_at]);
  const { value, running } = useLoop(true, PULSE_MS);
  const ring = useAnimatedStyle(() => {
    const t = Math.min(value.value / PULSE_FADE, 1);
    return { opacity: running ? 0.55 * (1 - t) : 0, transform: [{ scale: 1 + t * PULSE_GROW }] };
  }, [running]);
  const { title, detail } = zapCallStrip(call, now);
  return <View style={[styles.strip, { backgroundColor: withAlpha(green, 0.08), borderColor: withAlpha(green, 0.35) }]}>
    <View style={styles.dot} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <Animated.View style={[styles.fill, { backgroundColor: green }, ring]} />
      <View style={[styles.fill, { backgroundColor: green }]} />
    </View>
    <View style={styles.flex}>
      <Text numberOfLines={1} style={[styles.title, { color: c.text }]}>{title}</Text>
      <Text style={[styles.detail, { color: c.muted }]}>{detail}</Text>
    </View>
    <Button kind="danger" label={m.whatsapp_agent_call_hang_up()} onPress={onHangUp} loading={busy} />
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  // O cartão já separa por 8: com estas margens, fica a distância do desenho até o título e o texto.
  strip: {
    flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingVertical: theme.base.space[2], paddingHorizontal: theme.base.space[3],
    marginVertical: theme.base.space[0.5], borderRadius: theme.base.radius.sm, borderWidth: 1,
  },
  dot: { width: DOT, height: DOT },
  fill: { position: 'absolute', top: 0, left: 0, width: DOT, height: DOT, borderRadius: theme.base.radius.full },
  flex: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  detail: { fontSize: theme.base.text.xs, lineHeight: 18 },
}));
