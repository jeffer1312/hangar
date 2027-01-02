import { memo, useEffect, useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { FadeInDown, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { intlLocale, outsideDeedText, type ConnectedApp, type OutsideDeed, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { useSettingsColors, withAlpha } from '../config/colors';
import { SectionCard } from '../config/SectionCard';
import { Notice } from '../machines/parts';
import { OUT } from '../mainMachine/Stage';
import { deedDays, deedIcon } from './model';
import { useOutsideHistory } from './store';

/** Quantas aparecem antes de "Ver tudo". */
const SHORT = 5;

/** O que o app fez, da mais nova à mais velha. */
export function AppHistory({ server, app, name, k, live }: { server: Server; app: ConnectedApp; name: string; k: (field: string) => string; live: boolean }) {
  const c = useSettingsColors();
  const { history, failure, reading, older, retry } = useOutsideHistory(server, app.id, k, app.last_deed, live);
  const [all, setAll] = useState(false);
  // A lista que já abre pronta não entra em fila: só o que chega depois.
  const started = useRef(false);
  useEffect(() => { if (history) started.current = true; }, [history]);
  if (failure === 'missing') return null;
  // Recolhida, a falha de uma página antiga não diz respeito ao que está à vista.
  const broken = failure === 'failed' || (failure === 'older' && all);
  const items = history?.items ?? [];
  const shown = all ? items : items.slice(0, SHORT);
  return <SectionCard>
    <View style={styles.card}>
      <View style={styles.head}>
        <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.outside_apps_history_title({ app: name })}</Text>
        {items.length > SHORT ? <Link label={all ? m.outside_apps_history_less() : m.outside_apps_history_all()} onPress={() => { haptic.selection(); setAll(!all); }} /> : null}
      </View>
      {deedDays(shown).map((day) => <View key={day.key}>
        <Text accessibilityRole="header" style={[styles.day, { color: c.faint }]}>{day.title}</Text>
        {day.deeds.map((deed, index) => <DeedRow key={deed.id} deed={deed} first={index === 0} enters={started.current} />)}
      </View>)}
      {history && !items.length ? <Text style={[styles.note, { color: c.muted }]}>{m.outside_apps_history_empty()}</Text> : null}
      {!history && !failure ? <Text style={[styles.note, { color: c.muted }]}>{m.comum_carregando()}</Text> : null}
      {broken ? <><Notice error text={m.outside_apps_history_failed({ app: name })} /><Link label={m.outside_apps_retry()} onPress={() => { haptic.selection(); retry(); }} /></>
        : all && history?.more ? <Link label={reading ? m.comum_carregando() : m.outside_apps_history_more()} disabled={reading} onPress={() => { haptic.selection(); void older(); }} /> : null}
    </View>
  </SectionCard>;
}

function Link({ label, disabled = false, onPress }: { label: string; disabled?: boolean; onPress: () => void }) {
  const c = useSettingsColors();
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled }} disabled={disabled} onPress={onPress}
    style={({ pressed }) => [styles.link, (pressed || disabled) && styles.dim]}>
    <Text style={[styles.linkText, { color: c.accentText }]}>{label}</Text>
  </Pressable>;
}

const DeedRow = memo(function DeedRow({ deed, first, enters }: { deed: OutsideDeed; first: boolean; enters: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const { title, detail } = outsideDeedText(deed);
  const time = new Date(deed.at * 1000).toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' });
  const { warning } = theme.tokens.status;
  const paused = deed.action === 'paused';
  return <Animated.View accessible accessibilityLabel={[title, detail, time].filter(Boolean).join(', ')} style={[styles.row, !first && [styles.rule, { borderTopColor: c.border }]]}
    entering={still || !enters ? undefined : FadeInDown.duration(350).easing(OUT).withInitialValues({ transform: [{ translateY: 8 }] })}>
    <View style={[styles.square, { backgroundColor: paused ? withAlpha(warning, 0.15) : c.accentDim }]}><Icon name={deedIcon(deed.action)} size={16} color={paused ? warning : c.accentText} /></View>
    <View style={styles.texts}>
      <Text style={[styles.did, { color: c.text }]}>{title}</Text>
      {/* No que falhou, o corte é no nome: o "Não deu certo" do fim sempre aparece. */}
      {detail ? <Text numberOfLines={1} ellipsizeMode={deed.ok ? 'tail' : 'middle'} style={[styles.detail, { color: c.muted }]}>{detail}</Text> : null}
    </View>
    <Text style={[styles.time, { color: c.faint }]}>{time}</Text>
  </Animated.View>;
});

const styles = StyleSheet.create((theme) => ({
  card: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[2] },
  head: { minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  title: { flex: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  day: { marginTop: theme.base.space[2], marginBottom: theme.base.space[0.5], fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
  row: { minHeight: 50, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingVertical: theme.base.space[1] },
  rule: { borderTopWidth: 1 },
  square: { width: 32, height: 32, borderRadius: theme.base.radius.sm, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  texts: { flex: 1, minWidth: 0 },
  did: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  detail: { fontSize: theme.base.text.xs, lineHeight: 18 },
  time: { fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  note: { paddingBottom: theme.base.space[2], fontSize: theme.base.text.xs, lineHeight: 19 },
  link: { minHeight: 44, alignSelf: 'flex-start', justifyContent: 'center' },
  linkText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  dim: { opacity: 0.5 },
}));
