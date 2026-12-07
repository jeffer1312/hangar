import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, FadeOut, LinearTransition, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { AccountDevice, ConnectMachine } from '@hangar/core';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors } from '../config/colors';
import { MachineRow } from '../machines/MachineRows';
import { legendProps } from '../connect/ConnectLegend';
import { accountPhones, deviceLegend, machineLegend, testGroup } from '../connect/connectStore';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `aparelhos-do-connect`: as listas aparecem, a legenda do celular (cidade, uso, liberação) se destaca, a
// linha dos aparelhos de teste é tocada e sai da lista.
const CYCLE = 6;
const SHOW = 0.4;
const LEGEND = 1.4;
const TAP = 3.4;
const GONE = 4.2;
const STEPS = [SHOW, LEGEND, TAP, GONE];
// Parada: as listas inteiras com a legenda do celular em destaque.
const STILL = 2;
const TESTS = 3;
const MIN = 60;
const HOUR = 3600;
const DAY = 86_400;
const noop = () => {};

/** Listas à vista, legenda em destaque, linha de teste tocada e já fora da lista no instante `t`. */
export function frameAt(t: number) {
  return { shown: t >= SHOW, legend: t >= LEGEND && t < TAP, tapped: t >= TAP && t < GONE, gone: t >= GONE };
}

/** Celular, emuladores e computadores de exemplo, com tempos relativos a agora como o serviço manda. */
function sample(now: number) {
  const city = m.news_connect_devices_sample_city();
  const device = (id: string, name: string, extra: Partial<AccountDevice>): AccountDevice => ({
    device_id: id, name, status: 'approved', created_at: now - 4 * DAY, approved_at: now - 3 * DAY, revoked_at: null, kind: 'device', city, ...extra });
  const phone = device('phone', m.news_connect_devices_sample_phone(), { last_used: now - 5 * MIN });
  const tests = Array.from({ length: TESTS }, (_, i) =>
    device(`test-${i}`, m.news_connect_devices_sample_emulator(), { test: true, approved_at: now - DAY, last_used: now - (2 + i) * HOUR }));
  const machines: ConnectMachine[] = [
    { machine_id: 'on', name: m.news_connect_sample_machine(), host: '', online: true, city },
    { machine_id: 'off', name: m.news_auto_report_sample_machine(), host: '', online: false, last_seen: now - 6 * DAY,
      city: m.news_connect_devices_sample_city_far() },
  ];
  return { phone, tests, machines };
}

export function ConnectDevicesAnimation({ width }: { width: number }) {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const c = useSettingsColors();
  const [inView, setInView] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (!focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !inView;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const frame = frameAt(t);
  const { phone, tests, machines } = useMemo(() => sample(Date.now() / 1000), []);
  const listed = frame.gone ? [phone] : [phone, ...tests];
  const { total } = accountPhones(listed);
  const group = testGroup(tests);
  const layout = still ? undefined : LinearTransition.duration(260);
  const entering = still ? undefined : FadeIn.duration(260);
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <SectionCard icon="Smartphone" title={m.connect_devices_all()} count={frame.shown ? String(total) : undefined}>
      {frame.shown ? <Animated.View layout={layout} entering={entering} style={frame.legend && { backgroundColor: c.hover }}>
        <MachineRow title={phone.name} {...legendProps(deviceLegend(phone))} value={m.connect_device_revoke()} onPress={noop} />
      </Animated.View> : null}
      {frame.shown && !frame.gone ? <Animated.View layout={layout} entering={entering} exiting={still ? undefined : FadeOut.duration(220)}
        style={frame.tapped && { backgroundColor: c.hover }}>
        <MachineRow title={group.name} badge={m.connect_phones_test({ n: TESTS })} {...legendProps(group.legend)}
          value={m.connect_phones_test_revoke({ n: TESTS })} onPress={noop} />
      </Animated.View> : null}
    </SectionCard>
    <SectionCard icon="Laptop" title={m.connect_account_computers_title()}
      count={frame.shown ? m.connect_computers_count({ n: machines.length, online: machines.filter((machine) => machine.online).length }) : undefined}>
      {frame.shown ? machines.map((machine) => <Animated.View key={machine.machine_id} layout={layout} entering={entering}>
        <MachineRow title={machine.name} {...legendProps(machineLegend(machine, false))} onPress={noop} />
      </Animated.View>) : null}
    </SectionCard>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura reservada para as listas cheias: o cartão não pula quando elas aparecem.
  stage: {
    minHeight: 380, gap: theme.base.space[3], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
