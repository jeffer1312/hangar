import { useSyncExternalStore } from 'react';
import { Modal, Pressable, ScrollView, Text, View } from 'react-native';
import Svg, { Defs, G, LinearGradient, Path, RadialGradient, Rect, Stop } from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors } from '../config/colors';
import * as m from '@hangar/core/src/paraglide/messages';

// Cartão informativo da telemetria ligada pelo padrão: aparece uma vez, na abertura, e as duas
// respostas marcam o cartão como visto. Fechar sem tocar (voltar do Android) não grava: ele volta.

export type TelemetryNoticeChoice = 'ok' | 'settings' | undefined;
type Shown = { machines: string; done: (choice: TelemetryNoticeChoice) => void };

let shown: Shown | null = null;
const listeners = new Set<() => void>();
const publish = (next: Shown | null) => { shown = next; listeners.forEach((l) => l()); };
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l); }; };

/** Mostra o cartão para `machines` e resolve com o botão tocado (`undefined` = fechou sem tocar). */
export function showTelemetryNotice(machines: string): Promise<TelemetryNoticeChoice> {
  return new Promise((resolve) => publish({ machines, done: (choice) => { publish(null); resolve(choice); } }));
}

/** Na raiz do app, ao lado das outras folhas: o `askTelemetry` da abertura é quem o abre. */
export function TelemetryNoticeHost() {
  const current = useSyncExternalStore(subscribe, () => shown);
  if (!current) return null;
  return <Modal visible transparent animationType="fade" statusBarTranslucent onRequestClose={() => current.done(undefined)}>
    <TelemetryNoticeCard machines={current.machines} onAnswer={current.done} />
  </Modal>;
}

const SENDS: [IconName, () => string][] = [
  ['ChartColumn', m.telemetry_notice_sends_features],
  ['TriangleAlert', m.telemetry_notice_sends_failures],
  ['Monitor', m.telemetry_notice_sends_machine],
  ['Settings', m.telemetry_notice_sends_settings],
];
const NEVER: [IconName, () => string][] = [
  ['EyeOff', m.telemetry_notice_never_content],
  ['Lock', m.telemetry_notice_never_identity],
];

export function TelemetryNoticeCard({ machines, onAnswer }: { machines: string; onAnswer: (choice: 'ok' | 'settings') => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const answer = (choice: 'ok' | 'settings') => { haptic.selection(); onAnswer(choice); };
  const list = (items: [IconName, () => string][], color: string) => items.map(([icon, text]) => <View key={icon} style={styles.item}>
    <Icon name={icon} size={18} color={color} />
    <Text style={[styles.itemText, { color: c.text }]}>{text()}</Text>
  </View>);
  return <View accessibilityViewIsModal style={[styles.scrim, { backgroundColor: theme.ink.scrim }]}>
    <ScrollView contentContainerStyle={styles.center}>
      <View style={[styles.card, { backgroundColor: theme.tokens.bg.surface, borderColor: c.borderStrong }]}>
        <NoticeHero />
        <View style={styles.body}>
          <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.telemetry_notice_title()}</Text>
          <Text style={[styles.subtitle, { color: c.muted }]}>{m.telemetry_notice_subtitle()}</Text>
          <Text style={[styles.section, { color: c.muted }]}>{m.telemetry_notice_sends()}</Text>
          {list(SENDS, c.accent)}
          <Text style={[styles.section, { color: c.muted }]}>{m.telemetry_notice_never()}</Text>
          {list(NEVER, c.muted)}
          <Text style={[styles.machines, { color: c.faint }]}>{m.telemetry_notice_machines({ machines })}</Text>
          <View style={styles.buttons}>
            <Pressable accessibilityRole="button" accessibilityLabel={m.telemetry_notice_ok()} onPress={() => answer('ok')}
              style={[styles.button, { backgroundColor: theme.tokens.bg.hover }]}>
              <Text style={[styles.buttonText, { color: c.text }]}>{m.telemetry_notice_ok()}</Text>
            </Pressable>
            <Pressable accessibilityRole="button" accessibilityLabel={m.telemetry_notice_settings()} onPress={() => answer('settings')}
              style={[styles.button, { backgroundColor: c.text }]}>
              <Text style={[styles.buttonText, { color: theme.tokens.bg.surface }]}>{m.telemetry_notice_settings()}</Text>
            </Pressable>
          </View>
        </View>
      </View>
    </ScrollView>
  </View>;
}

// A faixa grafite da marca é igual nos dois temas, como o ícone do app; o interruptor leva o destaque.
const GRAPHITE = { mini: '#111214', bar: '#34373a', muted: '#7c8286', knob: '#ffffff' } as const;

function NoticeHero() {
  const { theme } = useUnistyles();
  return <View style={styles.hero} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <Svg style={StyleSheet.absoluteFill} width="100%" height="100%">
      <Defs>
        <RadialGradient id="telemetryHero" cx="30%" cy="10%" rx="120%" ry="90%">
          <Stop offset="0" stopColor="#5b6266" />
          <Stop offset="0.55" stopColor="#2a2d30" />
          <Stop offset="1" stopColor="#141617" />
        </RadialGradient>
      </Defs>
      <Rect width="100%" height="100%" fill="url(#telemetryHero)" />
    </Svg>
    <View style={[styles.mini, { backgroundColor: GRAPHITE.mini }]}>
      <View style={styles.miniRow}>
        <BrandTile size={44} />
        <View style={styles.miniBars}>
          <View style={[styles.bar, { width: '80%' }]} />
          <View style={[styles.bar, { width: '55%' }]} />
        </View>
      </View>
      <View style={[styles.miniRow, styles.spread]}>
        <View style={[styles.bar, { width: '55%' }]} />
        <View style={[styles.switch, { backgroundColor: theme.tokens.accent.base }]}><View style={styles.knob} /></View>
      </View>
      <View style={[styles.miniRow, styles.spread]}>
        <View style={[styles.bar, { width: '55%' }]} />
        <Icon name="Lock" size={12} color={GRAPHITE.muted} />
      </View>
    </View>
  </View>;
}

// `assets/brand/icon.svg`, o ícone do app.
const ARCS = ['M 34.18 138 A 76 76 0 1 1 165.82 138', 'M 49.59 116.38 A 53 53 0 1 1 150.41 116.38', 'M 70.16 103.14 A 30 30 0 1 1 129.84 103.14'];
function BrandTile({ size }: { size: number }) {
  return <Svg width={size} height={size} viewBox="0 0 200 200">
    <Defs>
      <LinearGradient id="brandTile" x1="0" y1="0" x2="0" y2="1">
        <Stop offset="0" stopColor="#303335" /><Stop offset="0.48" stopColor="#1b1d1f" /><Stop offset="1" stopColor="#141617" />
      </LinearGradient>
      <LinearGradient id="brandMetal" x1="0" y1="0" x2="0.18" y2="1">
        <Stop offset="0" stopColor="#ffffff" /><Stop offset="0.44" stopColor="#f1f1ec" /><Stop offset="1" stopColor="#b9bec0" />
      </LinearGradient>
    </Defs>
    <Rect x="1" y="1" width="198" height="198" rx="43" fill="url(#brandTile)" stroke="#586064" strokeWidth={2} />
    <Rect x="4" y="4" width="192" height="192" rx="40" fill="none" stroke="#ffffff" strokeOpacity={0.12} />
    <G fill="none" strokeLinecap="round" transform="translate(0 16)">
      <G stroke="#050607" strokeWidth={18} transform="translate(0 2)">{ARCS.map((d) => <Path key={d} d={d} />)}</G>
      <G stroke="url(#brandMetal)" strokeWidth={13}>{ARCS.map((d) => <Path key={d} d={d} />)}</G>
      <G stroke="#ffffff" strokeOpacity={0.45} strokeWidth={2.5} transform="translate(0 -2)">{ARCS.map((d) => <Path key={d} d={d} />)}</G>
    </G>
  </Svg>;
}

const styles = StyleSheet.create((theme) => ({
  scrim: { flex: 1 },
  center: { flexGrow: 1, justifyContent: 'center', alignItems: 'center', padding: theme.base.space[4] },
  card: { width: '100%', maxWidth: 440, borderRadius: theme.base.radius.lg, borderWidth: 1, overflow: 'hidden' },
  hero: { height: 150, alignItems: 'center', justifyContent: 'center' },
  mini: { width: 230, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  miniRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  miniBars: { flex: 1, gap: theme.base.space[1.5] },
  spread: { justifyContent: 'space-between' },
  bar: { height: 6, borderRadius: theme.base.radius.full, backgroundColor: GRAPHITE.bar },
  switch: { width: 26, height: 14, borderRadius: theme.base.radius.full },
  knob: { position: 'absolute', right: 2, top: 2, width: 10, height: 10, borderRadius: theme.base.radius.full, backgroundColor: GRAPHITE.knob },
  body: { paddingHorizontal: theme.base.space[6], paddingTop: theme.base.space[5], paddingBottom: theme.base.space[6], gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, textAlign: 'center' },
  subtitle: { fontSize: theme.base.text.xs, textAlign: 'center', marginBottom: theme.base.space[2] },
  section: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, marginTop: theme.base.space[2] },
  item: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2] },
  itemText: { flex: 1, fontSize: theme.base.text.sm },
  machines: { fontSize: theme.base.text.xs, textAlign: 'center', marginTop: theme.base.space[3] },
  buttons: { flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'center', gap: theme.base.space[2], marginTop: theme.base.space[3] },
  button: { minHeight: 44, paddingHorizontal: theme.base.space[5], borderRadius: theme.base.radius.full, justifyContent: 'center', alignItems: 'center' },
  buttonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
}));
