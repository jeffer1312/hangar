import { ActivityIndicator, ScrollView, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { useNow } from '../../ui/useNow';
import { superficie } from '../../theme/superficie';
import { useSettingsColors } from '../config/colors';
import { NightLink, NightTop, useServerLabel } from './NightParts';
import { nightLeftOut, type NightMachine } from './model';
import { refreshNight, useNight } from './store';

/** Quais máquinas entram e por que as outras ficam de fora. */
export function NightMachines({ onBack }: { onBack: () => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const insets = useSafeAreaInsets();
  const machines = useNight((s) => s.machines);
  const failures = useNight((s) => s.failures);
  const nowMs = useNow(true, 15_000);
  const label = useServerLabel();
  const failed = (id: string) => failures.find((failure) => failure.serverId === id)?.error;
  const reason = (machine: NightMachine) => machine.status === 'offline' ? m.night_machine_offline()
    : machine.status === 'old' ? m.night_machine_outdated() : machine.status === 'failed' ? machine.error : failed(machine.serverId) ?? (nightLeftOut(machine, machines, nowMs) ? m.night_outside() : null);
  const broken = machines.some((machine) => machine.status === 'offline' || machine.status === 'failed');
  return (
    <>
      <NightTop title={m.night_machines()} back onLeft={onBack} />
      <ScrollView contentContainerStyle={[styles.page, { paddingBottom: insets.bottom + 24 }]}>
        <View style={[styles.card, { backgroundColor: superficie(theme, 0.8), borderColor: c.border }]}>
          {machines.map((machine, index) => {
            const why = reason(machine);
            return (
              <View key={machine.serverId} accessible style={[styles.row, index > 0 && { borderTopWidth: 1, borderTopColor: c.border }]}>
                <View style={styles.texts}>
                  <Text style={[styles.name, { color: why ? c.muted : c.text }]}>{label(machine.serverId)}</Text>
                  {why ? <Text style={[styles.why, { color: machine.status === 'offline' || machine.status === 'old' ? c.faint : theme.tokens.status.warning }]}>{why}</Text> : null}
                </View>
                {machine.status === 'reading' ? <ActivityIndicator size="small" color={c.faint} /> : why ? null : <Icon name="Check" size={18} color={c.accentText} />}
              </View>
            );
          })}
        </View>
        {broken ? <NightLink label={m.lista_tentar_novamente()} onPress={() => void refreshNight()} /> : null}
      </ScrollView>
    </>
  );
}

const styles = StyleSheet.create((theme) => ({
  page: { padding: theme.base.space[4], gap: theme.base.space[3] },
  card: { borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  row: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2] },
  texts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  why: { fontSize: theme.base.text.xs },
}));
