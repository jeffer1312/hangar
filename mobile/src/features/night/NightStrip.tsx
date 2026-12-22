import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { nightDuration } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { useNow } from '../../ui/useNow';
import { useSettingsColors, withAlpha } from '../config/colors';
import { nightClock, nightTonight, type NightTonight } from './model';
import { turnOffNight, useNight } from './store';

export function nightStripTexts(night: Pick<NightTonight, 'endsAt' | 'skew' | 'sessions'>, nowMs: number): { title: string; detail: string } {
  if (night.endsAt === null) return { title: m.night_title(), detail: '' };
  const time = nightDuration(night.endsAt - night.skew - nowMs / 1000);
  return { title: m.night_until_long({ time: nightClock(night.endsAt) }),
    detail: night.sessions === 1 ? m.night_left_session({ time }) : night.sessions ? m.night_left_sessions({ time, count: night.sessions }) : m.night_left({ time }) };
}

/** A faixa desenhada, sem store: a lista e a animação da novidade usam a mesma. */
export function NightStripView({ title, detail, busy, onOpen, onOff }: {
  title: string; detail: string; busy?: boolean; onOpen?: () => void; onOff?: () => void;
}) {
  const c = useSettingsColors();
  return (
    <View style={[styles.strip, { backgroundColor: c.accentDim, borderColor: withAlpha(c.accent, 0.35) }]}>
      <Pressable style={styles.main} onPress={onOpen} disabled={!onOpen} accessibilityRole="button" accessibilityLabel={title} accessibilityValue={{ text: detail }}>
        <Icon name="Moon" size={18} color={c.accentText} />
        <View style={styles.texts}>
          <Text style={[styles.title, { color: c.text }]} numberOfLines={1}>{title}</Text>
          {detail ? <Text style={[styles.detail, { color: c.muted }]} numberOfLines={1}>{detail}</Text> : null}
        </View>
      </Pressable>
      <Pressable style={styles.off} onPress={onOff} disabled={!onOff || busy} accessibilityRole="button" accessibilityState={{ busy: !!busy }}>
        {busy ? <ActivityIndicator size="small" color={c.accentText} /> : <Text style={[styles.offText, { color: c.accentText }]}>{m.night_turn_off()}</Text>}
      </Pressable>
    </View>
  );
}

/** Modo ligado: até quando, quanto falta e o Desligar, no topo da lista. */
export function NightStrip() {
  const router = useRouter();
  const machines = useNight((s) => s.machines);
  const busy = useNight((s) => s.busy === 'stop');
  const now = useNow(machines.some((machine) => machine.view?.on), 15_000);
  const night = nightTonight(machines, now);
  if (!night) return null;
  const off = () => {
    void turnOffNight().then(() => {
      const [failure] = useNight.getState().failures;
      if (failure) toast.erro(failure.error);
    });
  };
  return <NightStripView {...nightStripTexts(night, now)} busy={busy} onOpen={() => router.push('/night' as never)} onOff={off} />;
}

const styles = StyleSheet.create((theme) => ({
  strip: { minHeight: 52, flexDirection: 'row', alignItems: 'center', borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous',
    marginHorizontal: theme.base.space[1], marginBottom: theme.base.space[2] },
  main: { flex: 1, minHeight: 50, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingLeft: theme.base.space[3] },
  texts: { flex: 1, minWidth: 0 },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  detail: { fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  off: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  offText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
}));
