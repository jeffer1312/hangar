import { useMemo, useState } from 'react';
import { ActivityIndicator, Pressable, SectionList, Switch, Text, TextInput, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { fold } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useNow } from '../../ui/useNow';
import { superficie } from '../../theme/superficie';
import { useServerIdents } from '../../stores/serverIdents';
import { useSessions } from '../../stores/sessions';
import { useSettingsColors } from '../config/colors';
import { listedNow } from '../sessions/useListedRows';
import { NightFailures, NightLink, NightTop, useServerLabel } from './NightParts';
import { nightLeftOut, nightKept, nightListed, nightMergeAll, nightPlaces, nightReleases, nightRowKey, nightRows, type NightEdits, type NightRow } from './model';
import { editNightSession, refreshNight, useNight } from './store';

type Section = { serverId: string; label: string; error: string | null; released: boolean; data: NightRow[] };

/** Quem entra no modo noite e quem pode mesclar, por máquina, das mais recentes. Com o modo ligado, cada toque vale na hora. */
export function NightSessions({ onBack }: { onBack: () => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const insets = useSafeAreaInsets();
  const machines = useNight((s) => s.machines);
  const edits = useNight((s) => s.edits);
  const wantedAll = useNight((s) => s.mergeAll);
  const failures = useNight((s) => s.failures);
  const labelOf = useServerLabel();
  const nowMs = useNow(true, 15_000);
  const all = nightMergeAll(machines, wantedAll, nowMs);
  const idents = useServerIdents();
  // Lidos uma vez: a linha que trocasse de lugar sob o dedo liberaria o merge da sessão errada.
  const [places, setPlaces] = useState(() => nightPlaces(useSessions.getState().rows, listedNow(idents)));
  const [query, setQuery] = useState('');
  const wanted = fold(query.trim());
  const sections = useMemo(() => machines.flatMap((machine): Section[] => {
    const label = labelOf(machine.serverId);
    // Fora do ar, desatualizada e fora da noite em curso estão em Máquinas; aqui só a que respondeu com erro diz por que não tem sessões.
    if (machine.status === 'failed') return wanted ? [] : [{ serverId: machine.serverId, label, error: machine.error, released: false, data: [] }];
    if (nightLeftOut(machine, machines, nowMs)) return [];
    const data = nightListed(machine.serverId, nightRows(machine, edits).filter((row) => fold(row.name).includes(wanted)), places);
    return data.length ? [{ serverId: machine.serverId, label, error: null, released: nightReleases(machine, wantedAll), data }] : [];
  }), [machines, edits, wantedAll, places, labelOf, wanted, nowMs]);
  const reading = machines.some((machine) => machine.status === 'reading');
  const surface = superficie(theme, 0.8);

  return (
    <>
      <NightTop title={m.night_sessions()} back onLeft={onBack}>
        <View style={[styles.search, { backgroundColor: surface, borderColor: c.border }]}>
          <Icon name="Search" size={16} color={c.faint} />
          <TextInput style={[styles.input, { color: c.text }]} value={query} onChangeText={setQuery} placeholder={m.night_pick_search()} placeholderTextColor={c.faint}
            accessibilityLabel={m.night_pick_search()} autoCapitalize="none" autoCorrect={false} returnKeyType="search" />
          {query ? <Pressable onPress={() => setQuery('')} style={styles.clear} accessibilityRole="button" accessibilityLabel={m.lista_filtro_limpar()}>
            <Icon name="X" size={16} color={c.muted} />
          </Pressable> : null}
        </View>
      </NightTop>
      <SectionList
        sections={sections}
        keyExtractor={(row, index) => `${row.name}:${index}`}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        stickySectionHeadersEnabled={false}
        contentContainerStyle={[styles.list, { paddingBottom: insets.bottom + 24 }]}
        renderSectionHeader={({ section }) => (
          <View style={styles.head}>
            <Text style={[styles.headText, styles.headName, { color: c.muted }]} numberOfLines={1} accessibilityRole="header">{section.label}</Text>
            {section.data.length ? <Text style={[styles.headText, { color: c.faint }]}>{m.night_can_merge_row()}</Text> : null}
          </View>
        )}
        renderSectionFooter={({ section }) => section.error ? (
          <View style={styles.failed}>
            <Text style={[styles.failedText, { color: theme.tokens.status.warning }]}>{section.error}</Text>
            <NightLink label={m.lista_tentar_novamente()} onPress={() => void refreshNight()} />
          </View>
        ) : null}
        renderItem={({ item, index, section }) => (
          <NightSessionRow row={section.released ? { ...item, canMerge: item.included } : item} onEdit={(edit) => {
            setPlaces((now) => nightKept(now, nightRowKey(section.serverId, item.name)));
            editNightSession(section.serverId, item.name, edit);
          }} first={index === 0} last={index === section.data.length - 1} surface={surface} />
        )}
        ListEmptyComponent={reading ? <View style={styles.empty}><ActivityIndicator color={c.faint} /><Text style={[styles.emptyText, { color: c.muted }]}>{m.comum_carregando()}</Text></View>
          : <View style={styles.empty}>
            <Text style={[styles.emptyText, { color: c.muted }]}>{m.night_pick_empty()}</Text>
            {query ? <NightLink label={m.lista_filtro_limpar()} onPress={() => setQuery('')} /> : null}
          </View>}
        ListFooterComponent={<View style={styles.footer}>
          <Text style={[styles.hint, { color: c.faint }]}>{all ? m.night_new_sessions_merge_hint() : m.night_new_sessions_hint()}</Text>
          <NightFailures failures={failures} />
        </View>}
      />
    </>
  );
}

function NightSessionRow({ row, onEdit, first, last, surface }: { row: NightRow; onEdit: (edit: NightEdits[string]) => void; first: boolean; last: boolean; surface: string }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const locked = useNight((s) => s.busy === 'start' || s.busy === 'stop');
  return (
    <View style={[styles.row, { backgroundColor: surface, borderColor: c.border }, first && styles.rowFirst, last && styles.rowLast]}>
      <Pressable style={styles.pick} disabled={locked} accessibilityRole="checkbox" accessibilityLabel={row.name} accessibilityState={{ checked: row.included, disabled: locked }}
        accessibilityHint={row.included ? undefined : m.night_outside()}
        onPress={() => { haptic.selection(); onEdit({ included: !row.included }); }}>
        <View style={[styles.box, row.included ? { backgroundColor: c.accent, borderColor: c.accent } : { borderColor: c.borderStrong }]}>
          {row.included ? <Icon name="Check" size={12} color={theme.ink.onAccent} /> : null}
        </View>
        <View style={styles.texts}>
          <Text style={[styles.name, { color: row.included ? c.text : c.faint }]} numberOfLines={2}>{row.name}</Text>
          {row.included ? null : <Text style={[styles.outside, { color: c.faint }]}>{m.night_outside()}</Text>}
        </View>
      </Pressable>
      {row.included ? <Switch value={row.canMerge} disabled={locked} trackColor={{ true: c.accent }} accessibilityLabel={`${row.name}, ${m.night_can_merge_row()}`}
        onValueChange={(canMerge) => { haptic.selection(); onEdit({ canMerge }); }} /> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  search: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], marginHorizontal: theme.base.space[4], marginTop: theme.base.space[2],
    paddingLeft: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  input: { flex: 1, minHeight: 44, fontSize: theme.base.text.base },
  clear: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  list: { paddingHorizontal: theme.base.space[4] },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingTop: theme.base.space[4], paddingBottom: theme.base.space[1.5], paddingHorizontal: theme.base.space[1] },
  headText: { fontSize: theme.base.text.xs },
  headName: { flex: 1 },
  row: { minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingRight: theme.base.space[3], borderLeftWidth: 1, borderRightWidth: 1, borderTopWidth: 1 },
  rowFirst: { borderTopLeftRadius: theme.base.radius.lg, borderTopRightRadius: theme.base.radius.lg },
  rowLast: { borderBottomWidth: 1, borderBottomLeftRadius: theme.base.radius.lg, borderBottomRightRadius: theme.base.radius.lg },
  pick: { flex: 1, minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingLeft: theme.base.space[3], paddingVertical: theme.base.space[2] },
  box: { width: 20, height: 20, borderRadius: theme.base.radius.xs, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  texts: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm },
  outside: { fontSize: theme.base.text.xxs },
  failed: { gap: theme.base.space[1], paddingHorizontal: theme.base.space[1] },
  failedText: { fontSize: theme.base.text.xs },
  empty: { alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[8] },
  emptyText: { fontSize: theme.base.text.sm, textAlign: 'center' },
  footer: { gap: theme.base.space[3], paddingTop: theme.base.space[3], paddingHorizontal: theme.base.space[1] },
  hint: { fontSize: theme.base.text.xs },
}));
