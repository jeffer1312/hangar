import { useCallback, useEffect, useRef, useState } from 'react';
import { ActivityIndicator, BackHandler, Platform, Pressable, Switch, Text, View } from 'react-native';
import { GestureHandlerRootView, ScrollView } from 'react-native-gesture-handler';
import { useFocusEffect, useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { defaultNightEnd, minuteOfDay, nightEnd } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useNow } from '../../ui/useNow';
import { superficie } from '../../theme/superficie';
import { useSettingsColors } from '../config/colors';
import { NightDial } from './NightDial';
import { NightMachines } from './NightMachines';
import { NightFailures, NightLink, NightTop, useServerLabel } from './NightParts';
import { NightSessions } from './NightSessions';
import { nightClock, nightClosing, nightClosingFailed, nightDayLabel, nightLeftOut, nightMergeAll, nightMergeLabel, nightOn, nightReleases, nightRows, nightSessionsLabel, nightTonight } from './model';
import { pickNightEnd, refreshNight, setNightMergeAll, turnOffNight, turnOnNight, updateNight, useNight } from './store';

type Page = 'home' | 'sessions' | 'machines';

/** Ligar, mudar e desligar o modo noite. As três páginas são da mesma folha: arrastar para baixo fecha tudo. */
export function NightSheet() {
  const router = useRouter();
  const [page, setPage] = useState<Page>('home');
  const close = useCallback(() => (router.canGoBack() ? router.back() : router.replace('/')), [router]);
  useEffect(() => { void refreshNight(); }, []);
  useEffect(() => {
    useNight.setState({ sheetOpen: true });
    return () => useNight.setState({ sheetOpen: false });
  }, []);
  useFocusEffect(useCallback(() => {
    if (Platform.OS !== 'android') return;
    const sub = BackHandler.addEventListener('hardwareBackPress', () => {
      if (page === 'home') return false;
      setPage('home');
      return true;
    });
    return () => sub.remove();
  }, [page]));

  return (
    <GestureHandlerRootView style={styles.root}>
      {page === 'home' ? <NightHome onClose={close} onPage={setPage} />
        : page === 'sessions' ? <NightSessions onBack={() => setPage('home')} />
          : <NightMachines onBack={() => setPage('home')} />}
    </GestureHandlerRootView>
  );
}

function NightHome({ onClose, onPage }: { onClose: () => void; onPage: (page: Page) => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const { machines, edits, mergeAll, endMinute, busy, failures } = useNight();
  const serverLabel = useServerLabel();
  const nowMs = useNow(true, 15_000);
  const [dragging, setDragging] = useState(false);
  const picked = useRef(false);

  const night = nightTonight(machines, nowMs);
  const on = night !== null;
  const now = new Date(nowMs);
  const kept = on ? (night.endsAt === null ? null : new Date(night.endsAt * 1000)) : defaultNightEnd(now);
  const end = kept && endMinute !== null ? nightEnd(now, endMinute) : kept;
  const started = on && night.startedAt !== null ? new Date(night.startedAt * 1000) : null;
  const seconds = end ? (end.getTime() - nowMs) / 1000 - (on && endMinute === null ? night.skew : 0) : null;

  const answering = machines.filter((machine) => machine.status === 'ok');
  const reading = !answering.length && machines.some((machine) => machine.status === 'reading');
  const closing = !on && nightClosing(machines);
  const stuck = closing && nightClosingFailed(machines);
  const inNight = answering.filter((machine) => !nightLeftOut(machine, machines, nowMs));
  const rows = inNight.flatMap((machine) => nightRows(machine, edits, nightReleases(machine, mergeAll)));
  const all = nightMergeAll(machines, mergeAll, nowMs);
  const outdated = inNight.filter((machine) => machine.view?.merge_all == null).map((machine) => serverLabel(machine.serverId));
  const inside = on ? machines.filter((machine) => nightOn(machine, nowMs)).length : answering.length;
  // Sem hora de fim o estado da máquina não se lê: só dá para desligar.
  const readable = !on || end !== null;
  const working = busy === 'start' || busy === 'stop';
  const locked = working || closing;
  const turnsOff = on || stuck;
  const ready = turnsOff || (!closing && answering.length > 0);

  const pick = (minute: number) => { picked.current = true; pickNightEnd(minute); };
  const commit = () => {
    if (!picked.current) return;
    picked.current = false;
    if (on) void updateNight();
  };
  const adjust = (delta: number) => {
    if (!end || locked) return;
    pick(minuteOfDay(nightEnd(new Date(), (minuteOfDay(end) + delta + 24 * 60) % (24 * 60))));
    commit();
  };
  const toggle = () => {
    haptic.light();
    if (turnsOff) { void turnOffNight().then((ok) => (ok ? haptic.success() : haptic.error())); return; }
    // A hora é a da batida do dedo, não a do último quadro.
    const at = new Date();
    void turnOnNight((endMinute === null ? defaultNightEnd(at) : nightEnd(at, endMinute)).getTime() / 1000)
      .then((ok) => (ok ? haptic.success() : haptic.error()));
  };

  return (
    <>
      <NightTop title={m.night_title()} onLeft={onClose} right={
        <Pressable onPress={toggle} disabled={working || !ready} style={styles.go} accessibilityRole="button"
          accessibilityState={{ busy: working, disabled: working || !ready }}
          accessibilityLabel={turnsOff ? m.night_turn_off() : m.night_turn_on()}>
          <View style={[styles.goFace, { backgroundColor: turnsOff ? theme.tokens.fillSubtle : c.accent, opacity: ready ? 1 : 0.5 }]}>
            {working ? <ActivityIndicator size="small" color={turnsOff ? c.text : theme.ink.onAccent} />
              : <Text style={[styles.goText, { color: turnsOff ? c.text : theme.ink.onAccent }]} maxFontSizeMultiplier={1.3}>{turnsOff ? m.night_turn_off() : m.night_turn_on()}</Text>}
          </View>
        </Pressable>
      } />
      <ScrollView scrollEnabled={!dragging} contentContainerStyle={[styles.home, { paddingBottom: insets.bottom + 24 }]}>
        <View style={styles.times}>
          {on ? <NightTime label={m.night_started()} value={started ? nightClock(night.startedAt!) : '—'} line={started ? nightDayLabel(started, now) : ''} />
            : <NightTime label={m.night_starts()} value={m.night_now()} line={nightClock(nowMs / 1000)} />}
          <NightTime label={m.night_ends()} value={end ? nightClock(end.getTime() / 1000) : '—'} line={end ? nightDayLabel(end, now) : ''} />
        </View>
        <NightDial size={220} now={minuteOfDay(now)} start={started ? minuteOfDay(started) : minuteOfDay(now)} end={end ? minuteOfDay(end) : null}
          on={on} seconds={seconds} valueText={end ? `${nightClock(end.getTime() / 1000)}, ${nightDayLabel(end, now)}` : undefined}
          onStep={locked ? undefined : pick} onCommit={commit} onDragging={setDragging} onAdjust={adjust} />
        {stuck ? <View style={styles.state} accessibilityRole="alert">
          <Text style={[styles.stateText, { color: theme.tokens.status.warning }]}>{m.night_closing_failed()}</Text>
        </View> : closing ? <View style={styles.state} accessibilityLiveRegion="polite">
          <ActivityIndicator size="small" color={c.faint} />
          <Text style={[styles.stateText, { color: c.muted }]}>{m.night_closing()}</Text>
        </View> : null}
        {reading ? <View style={styles.state}>
          <ActivityIndicator size="small" color={c.faint} />
          <Text style={[styles.stateText, { color: c.muted }]}>{m.comum_carregando()}</Text>
        </View> : (
          <View style={[styles.card, { backgroundColor: superficie(theme, 0.8), borderColor: c.border }]}>
            <NightLine first label={m.night_sessions()} value={nightSessionsLabel(rows)} disabled={!answering.length || !readable} onPress={() => onPage('sessions')} />
            <NightMergeAll on={all} disabled={outdated.length === inNight.length || !readable || locked}
              hint={outdated.length ? m.night_merge_all_outdated({ machines: outdated.join(', ') }) : m.night_merge_all_hint()} />
            <NightLine label={m.night_can_merge()} value={nightMergeLabel(rows, all)} disabled={!answering.length || !readable} onPress={() => onPage('sessions')} />
            <NightLine label={m.night_machines()} value={m.night_machines_of({ on: inside, total: machines.length })} onPress={() => onPage('machines')} />
          </View>
        )}
        <NightFailures failures={failures} />
        <NightLink label={m.night_history()} onPress={() => router.replace('/night-history' as never)} />
      </ScrollView>
    </>
  );
}

function NightTime({ label, value, line }: { label: string; value: string; line: string }) {
  const c = useSettingsColors();
  return (
    <View style={styles.time} accessible>
      <Text style={[styles.timeSmall, { color: c.muted }]}>{label}</Text>
      <Text style={[styles.timeValue, { color: c.text }]} maxFontSizeMultiplier={1.4}>{value}</Text>
      <Text style={[styles.timeSmall, { color: c.muted }]}>{line}</Text>
    </View>
  );
}

function NightMergeAll({ on, disabled, hint }: { on: boolean; disabled: boolean; hint: string }) {
  const c = useSettingsColors();
  return (
    <View style={[styles.line, { borderTopWidth: 1, borderTopColor: c.border }, disabled && { opacity: 0.5 }]}>
      <View style={styles.lineTexts}>
        <Text style={[styles.lineName, { color: c.text }]}>{m.night_merge_all()}</Text>
        <Text style={[styles.lineHint, { color: c.faint }]}>{hint}</Text>
      </View>
      <Switch value={on} disabled={disabled} trackColor={{ true: c.accent }} accessibilityLabel={m.night_merge_all()} accessibilityHint={hint}
        onValueChange={(next) => { haptic.selection(); setNightMergeAll(next); }} />
    </View>
  );
}

function NightLine({ label, value, onPress, disabled, first }: { label: string; value: string; onPress: () => void; disabled?: boolean; first?: boolean }) {
  const c = useSettingsColors();
  return (
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={label} accessibilityValue={{ text: value }}
      style={({ pressed }) => [styles.line, !first && { borderTopWidth: 1, borderTopColor: c.border }, disabled && { opacity: 0.5 }, pressed && { backgroundColor: c.hover }]}>
      <Text style={[styles.lineLabel, { color: c.text }]}>{label}</Text>
      <Text style={[styles.lineValue, { color: c.muted }]} numberOfLines={1}>{value}</Text>
      <Icon name="ChevronRight" size={16} color={c.faint} />
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  // Sem recuo: a folha do iPhone desconta da rolagem só a altura do cabeçalho.
  root: { flex: 1 },
  go: { minWidth: 44, minHeight: 44, justifyContent: 'center' },
  goFace: { minHeight: 36, minWidth: 72, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[4], alignItems: 'center', justifyContent: 'center' },
  goText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  home: { paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[3], gap: theme.base.space[4] },
  times: { flexDirection: 'row' },
  time: { flex: 1, alignItems: 'center' },
  timeSmall: { fontSize: theme.base.text.xs },
  timeValue: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] },
  card: { borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  line: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2] },
  lineLabel: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  lineTexts: { flex: 1, minWidth: 0 },
  lineName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  lineHint: { fontSize: theme.base.text.xxs },
  lineValue: { fontSize: theme.base.text.sm, flexShrink: 1, fontVariant: ['tabular-nums'] },
  state: { minHeight: 44, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2] },
  stateText: { fontSize: theme.base.text.sm, flexShrink: 1, textAlign: 'center' },
}));
