import { Text, View } from 'react-native';
import Svg, { Defs, RadialGradient, Rect, Stop } from 'react-native-svg';
import { StyleSheet } from 'react-native-unistyles';
import { intlLocale, type MemoryConfig, type MemoryStats } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Collapse, usePalette } from '../assistant/AssistantPageParts';
import { SEAL_HERO_SIZE, SettingsSeal } from '../config/SettingsSeal';
import { Foot, Grid2, Group, Pill, Row, Section, SectionLink, StateRow, StepNumber, Switch, WeekBars } from './pageParts';
import { usd } from './memoryPageModel';
import { MemoryVideo } from './MemoryVideo';
import type { Load } from './useMemoryPage';

/** O topo: estado ligado/desligado em todas as máquinas, o próximo sonho e os dois botões. */
export function MemoryHero({ config, machines, nextDream, dreaming, canDream, busy, onToggle, onHow, onDream, onRetry }: {
  config: Load<MemoryConfig>; machines: number; nextDream: string; dreaming: boolean; canDream: boolean; busy: boolean;
  onToggle: (enabled: boolean) => void; onHow: () => void; onDream: () => void; onRetry: () => void;
}) {
  const p = usePalette();
  const on = config.kind === 'ok' && config.data.enabled;
  const where = machines === 1 ? m.mobile_memory_machines_one() : machines > 1 ? m.mobile_memory_machines({ n: machines }) : '';
  const meta = config.kind === 'ok' ? [where, on ? nextDream : ''].filter(Boolean).join(' · ') : '';
  return (
    <View style={[styles.hero, { backgroundColor: p.s1, borderColor: p.line }]}>
      <Svg style={StyleSheet.absoluteFill} viewBox="0 0 100 100" preserveAspectRatio="none">
        <Defs>
          <RadialGradient id="memoryGlow" cx="0" cy="0" rx="120" ry="140" fx="0" fy="0" gradientUnits="userSpaceOnUse">
            <Stop offset="0" stopColor={p.acc} stopOpacity={0.22} /><Stop offset="0.6" stopColor={p.acc} stopOpacity={0} />
          </RadialGradient>
        </Defs>
        <Rect x="0" y="0" width="100" height="100" fill="url(#memoryGlow)" />
      </Svg>
      <View style={styles.h1}>
        <SettingsSeal page="memory" size={SEAL_HERO_SIZE} />
        <View style={styles.h1Texts}>
          {config.kind === 'ok' ? <Text style={[styles.tt, { color: on ? p.ok : p.sub }]} accessibilityRole="header">
            {on ? m.mobile_memory_on() : m.mobile_memory_off()}
          </Text> : null}
          {/* Sem a configuração, o estado é desconhecido: no lugar de "Desligada", o que está acontecendo. */}
          {config.kind === 'loading' ? <Text style={[styles.meta, { color: p.sub }]}>{m.comum_carregando()}</Text> : null}
          {config.kind === 'error' ? <Text selectable style={[styles.meta, { color: p.danger }]} accessibilityRole="alert">{config.text}</Text> : null}
          {meta ? <Text style={[styles.meta, { color: p.sub }]}>{meta}</Text> : null}
        </View>
        <Switch value={on} label={m.mobile_memory_toggle_label()} disabled={config.kind !== 'ok' || busy} onChange={onToggle} />
      </View>
      <Text style={[styles.lead, { color: p.ink }]}>{m.mobile_memory_lead()}</Text>
      <View style={styles.buttons}>
        {config.kind === 'error' ? <Pill label={m.lista_tentar_novamente()} onPress={onRetry} />
          : <Pill label={m.mobile_memory_how_title()} onPress={onHow} />}
        <Pill label={dreaming ? m.dream_running() : m.dream_run_now()} primary disabled={!canDream || dreaming} onPress={onDream} />
      </View>
    </View>
  );
}

const STEPS = [
  [m.mobile_memory_step_1, m.mobile_memory_step_1_hint],
  [m.mobile_memory_step_2, m.mobile_memory_step_2_hint],
  [m.mobile_memory_step_3, m.mobile_memory_step_3_hint],
  [m.mobile_memory_step_4, m.mobile_memory_step_4_hint],
] as const;

/** "Como funciona": o vídeo e os quatro passos em lista; Esconder recolhe e o botão do topo traz de volta. */
export function MemoryHow({ open, onHide, onLayout }: { open: boolean; onHide: () => void; onLayout: (y: number) => void }) {
  return (
    <View onLayout={(e) => onLayout(e.nativeEvent.layout.y)}>
      <Collapse open={open}>
        <Section style={styles.how} title={m.mobile_memory_how_title()} right={<SectionLink label={m.mobile_memory_how_hide()} onPress={onHide} />}>
          <MemoryVideo />
          <Group>
            {STEPS.map(([title, hint], i) => (
              <Row key={i} alignTop leading={<StepNumber n={i + 1} />} title={title()} description={hint()}
                label={`${i + 1}. ${title()}. ${hint()}`} />
            ))}
          </Group>
          <Foot>{m.mobile_memory_how_foot()}</Foot>
        </Section>
      </Collapse>
    </View>
  );
}

/** Os quatro números da semana, um cartão cada, com as barrinhas dos sete dias. */
export function MemoryStatsBlock({ stats, onRetry }: { stats: Load<MemoryStats>; onRetry: () => void }) {
  if (stats.kind === 'off') return <Section title={m.mobile_memory_week()}><StateRow text={m.mobile_memory_off_hint()} /></Section>;
  if (stats.kind === 'error') {
    return <Section title={m.mobile_memory_week()}>
      <StateRow error text={stats.text} retryLabel={m.lista_tentar_novamente()} onRetry={onRetry} />
    </Section>;
  }
  const locale = intlLocale();
  const n = (v: number) => v.toLocaleString(locale);
  const data = stats.kind === 'ok' ? stats.data : null;
  const dash = '—';
  return (
    <Section title={m.mobile_memory_week()}>
      <Grid2>
        <StatCard label={m.mobile_memory_stat_notes()} value={data ? n(data.notes.total) : dash}
          detail={data ? m.mobile_memory_stat_notes_new({ n: n(data.notes.new_week) }) : ''} days={data?.notes.daily} />
        <StatCard label={m.mobile_memory_stat_uses()} value={data ? n(data.uses.search + data.uses.read) : dash}
          detail={data ? m.mobile_memory_stat_uses_detail({ search: n(data.uses.search), read: n(data.uses.read) }) : ''} days={data?.uses.daily} />
        <StatCard label={m.mobile_memory_stat_dreams()} value={data?.dreams ? n(data.dreams.runs) : dash}
          detail={!data ? '' : data.dreams ? m.mobile_memory_stat_dreams_detail({ n: n(data.dreams.notes_changed) }) : m.mobile_memory_dreamer_offline()}
          days={data?.dreams?.daily} />
        <StatCard label={m.mobile_memory_stat_month()} value={data?.month ? usd(data.month.key_usd, locale) : dash}
          detail={!data?.month?.cap_known ? '' : data.month.cap_usd !== undefined
            ? m.mobile_memory_stat_month_cap({ cap: usd(data.month.cap_usd, locale) }) : m.mobile_memory_no_cap()} days={data?.month?.daily} />
      </Grid2>
    </Section>
  );
}

function StatCard({ label, value, detail, days }: { label: string; value: string; detail: string; days?: readonly number[] }) {
  const p = usePalette();
  return (
    <View style={[styles.card, { backgroundColor: p.s1, borderColor: p.line }]} accessible accessibilityLabel={[label, value, detail].filter(Boolean).join('. ')}>
      <Text style={[styles.k, { color: p.sub }]}>{label}</Text>
      <Text style={[styles.v, { color: value === '—' ? p.ter : p.ink }]} numberOfLines={1} adjustsFontSizeToFit>{value}</Text>
      {detail ? <Text style={[styles.dd, { color: p.ter }]}>{detail}</Text> : null}
      {days?.length ? <WeekBars days={days} /> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  how: { paddingTop: theme.base.space[5] },
  hero: { borderRadius: theme.base.radius.xl, borderWidth: 1, overflow: 'hidden', padding: theme.base.space[4] },
  h1: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  h1Texts: { flex: 1, minWidth: 0 },
  tt: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold },
  meta: { fontSize: theme.base.text.xs, lineHeight: 18 },
  lead: { fontSize: theme.base.text.sm, lineHeight: 21, marginTop: theme.base.space[3] },
  buttons: { flexDirection: 'row', gap: theme.base.space[2], marginTop: theme.base.space[3] },
  card: { flexGrow: 1, borderRadius: theme.base.radius.lg, borderWidth: 1, padding: theme.base.space[3] },
  k: { fontSize: theme.base.text.xxs, lineHeight: 16 },
  v: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'], marginTop: theme.base.space[0.5] },
  dd: { fontSize: theme.base.text.xxs, lineHeight: 16 },
}));
