import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import Animated, { FadeIn, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withTiming } from 'react-native-reanimated';
import { compactPct, compactPoint, contextTone, parseStatusLine, type StatusFields } from '@hangar/core';
import { CompactLimitEditor, TextButton, tokensLabel, useCompactLimitEditable } from '../features/compactLimit/CompactLimit';
import { Icon, type IconName } from '../ui/Icon';
import { EASE_OUT, FADE_OUT, SLIDE } from '../ui/motion';
import { chatStore } from '../stores/chat';
import { useSessions } from '../stores/sessions';
import { contextColor } from './ContextBar';
import { ContextGauge } from './ContextGauge';
import { SettingsCard } from './SessionSettingsFrame';
import { compactLine, settingsLabel, usageNumbers, usageWindows, type UsageNumber, type UsageWindow } from './usage';
import { useAgyUsageWindows } from './useAgyUsageWindows';
import * as m from '@hangar/core/src/paraglide/messages';

interface Props {
  serverId: string;
  name: string;
  onOpenLimits: () => void;
  showTitle?: boolean;
}

const clamp = (n: number) => Math.min(100, Math.max(0, n));
const tokens = (n: number) => (n < 1000 ? String(n) : tokensLabel(Math.round(n / 1000)));
// Só para a janela: a de "1 milhão" de alguns modelos é 1.048.576.
const isMillion = (total: number) => Math.abs(total - 1_000_000) < 50_000;
// O prazo chega como "1h55m", "em 2 h" ou um dia da semana: só o primeiro pede a preposição.
const backIn = (when: string) => (/^\d/.test(when) ? m.usage_back_in({ when }) : m.usage_back_at({ when }));
const ROOM = { calm: m.usage_room_calm, near: m.usage_room_near, full: m.usage_room_full };
const QUOTA = { '5h': m.usage_quota_5h, '7d': m.usage_quota_7d, '30d': m.usage_quota_30d };

// Lê só o que o SSE já trouxe; sem dado, mostra o vazio.
export function UsagePanel({ serverId, name, onOpenLimits, showTitle = true }: Props) {
  const { theme } = useUnistyles();
  const chat = chatStore(serverId, name);
  const statusLine = chat.use((s) => s.statusLine);
  const stats = chat.use((s) => s.stats);
  const turnState = chat.use((s) => s.stateEvent?.state);
  const session = useSessions((s) => s.byServerRecord?.[serverId]?.find((x) => x.name === name)
    ?? s.rows.find((x) => x.serverId === serverId && x.name === name) ?? null);
  const editable = useCompactLimitEditable(serverId, session);
  const [moreOpen, setMoreOpen] = useState(false);
  const f = useMemo(() => parseStatusLine(statusLine, session), [statusLine, session]);
  const agyWindows = useAgyUsageWindows(serverId, session, turnState === 'idle');
  const windows = useMemo(() => { const own = usageWindows(f); return own.length ? own : agyWindows; }, [f, agyWindows]);
  const isCodex = session?.provider === 'codex';
  const slide = useReducedMotion() ? undefined : SLIDE;

  const cost = f?.costUsd != null ? `$${f.costUsd.toFixed(2)}` : undefined;
  const tiles: { icon: IconName; value: string; label: string }[] = [];
  if (cost) tiles.push({ icon: 'CircleDollarSign', value: cost, label: m.usage_tile_cost() });
  if (f?.sessionTime) tiles.push({ icon: 'Clock', value: f.sessionTime, label: m.usage_tile_time() });
  if (stats) tiles.push({ icon: 'MessageCircle', value: String(stats.turns), label: stats.turns === 1 ? m.usage_tile_turn() : m.uso_num_turnos() });
  if (stats?.cache_pct != null) tiles.push({ icon: 'Database', value: `${stats.cache_pct}%`, label: m.usage_tile_cache() });
  const more: UsageNumber[] = stats ? usageNumbers(stats) : [];
  if (f?.model) more.push({ label: m.composer_modelo(), value: settingsLabel(f.model, f.effort) });
  if (f?.repo || f?.branch) more.push({ label: m.uso_linha_projeto(), value: [f.repo, f.branch].filter(Boolean).join(' · ') });
  const hasCtx = typeof f?.ctxPct === 'number' && isFinite(f.ctxPct);
  // Statusline sem marcador reconhecido continua visível crua, como a faixa antiga fazia.
  const parsed = hasCtx || !!cost || !!f?.sessionTime || !!f?.model || !!f?.repo || !!f?.branch || windows.length > 0;
  const empty = !parsed && !stats && !statusLine;

  return (
      <ScrollView contentContainerStyle={styles.inner} nestedScrollEnabled accessibilityLabel={m.uso_aria()}>
        {showTitle ? <Text style={styles.title} accessibilityRole="header">{m.uso_titulo()}</Text> : null}

        {empty ? <Text style={styles.sub}>{m.uso_vazio()}</Text> : null}

        {f && hasCtx ? <ContextCard status={f} serverId={serverId} editable={editable} /> : null}

        {windows.length ? <Animated.View layout={slide} style={styles.quotas}>{windows.map((w) => <QuotaTile key={w.key} quota={w} />)}</Animated.View> : null}

        {tiles.length || more.length ? (
          <SettingsCard order={2}>
            {tiles.length ? <View style={styles.numbers} accessibilityLabel={m.stats_faixa_aria()}>
              {tiles.map((it) => <View key={it.label} style={styles.number} accessible accessibilityLabel={`${it.value} ${it.label}`}>
                <Icon name={it.icon} size={21} />
                <View style={styles.grow}>
                  <Text style={styles.numberValue} numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.8}>{it.value}</Text>
                  <Text style={styles.small}>{it.label}</Text>
                </View>
              </View>)}
            </View> : null}
            {tiles.length && more.length ? <View style={styles.line}>
              <Text style={styles.lineText}>{m.usage_more()}</Text>
              <TextButton label={moreOpen ? m.compact_limit_close() : m.usage_see_all()} onPress={() => setMoreOpen(!moreOpen)} />
            </View> : null}
            {more.length && (moreOpen || !tiles.length) ? <Reveal>{more.map((row) => (
              <View key={row.label} style={styles.row}>
                <Text style={styles.rowLabel}>{row.label}</Text>
                <Text style={styles.rowValue} numberOfLines={2}>{row.value}</Text>
              </View>
            ))}</Reveal> : null}
          </SettingsCard>
        ) : null}

        {!parsed && statusLine ? (
          <SettingsCard title={m.uso_statusline()}><Text style={styles.raw} selectable>{statusLine}</Text></SettingsCard>
        ) : null}

        {isCodex ? (
          <Pressable
            onPress={onOpenLimits}
            style={({ pressed }) => [styles.link, pressed && styles.pressed]}
            accessibilityRole="button"
            accessibilityLabel={m.codex_limites_titulo()}
          >
            <Icon name="CircleDollarSign" size={19} />
            <Text style={styles.linkText}>{m.codex_limites_titulo()}</Text>
            <Icon name="ChevronRight" size={17} color={theme.tokens.text.muted} />
          </Pressable>
        ) : null}
      </ScrollView>
  );
}

function ContextCard({ status, serverId, editable }: { status: StatusFields; serverId: string; editable: boolean }) {
  const [limitOpen, setLimitOpen] = useState(false);
  // O que a barra mostra antes de salvar: o risco e a frase andam junto.
  const [picked, setPicked] = useState<number | null | undefined>(undefined);
  const contextK = status.ctxTotal ? Math.round(status.ctxTotal / 1000) : null;
  const f = picked === undefined ? status
    : { ...status, ctxCompactAt: picked === null ? undefined : compactPoint(picked, contextK) * 1000, ctxCompactAuto: picked === null };
  const ctxPct = status.ctxPct ?? 0;
  const compact = compactPct(f.ctxCompactAt, f.ctxTotal);
  const compacts = compactLine(f, tokens);
  return <SettingsCard>
    <View style={styles.context}>
      <ContextGauge pct={ctxPct} compact={compact} />
      <View style={styles.grow}>
        <Text style={styles.room} accessibilityRole="header">{ROOM[contextTone(ctxPct, compact)]()}</Text>
        {f.ctxUsed != null ? <Text style={styles.sub}>{f.ctxTotal ? (isMillion(f.ctxTotal) ? m.usage_context_used_million({ used: tokens(f.ctxUsed) }) : m.usage_context_used({ used: tokens(f.ctxUsed), total: tokens(f.ctxTotal) }))
          : `${tokens(f.ctxUsed)} ${m.ctx_tokens()}`}</Text> : null}
      </View>
    </View>
    {compacts || editable ? (
      <View style={styles.line}>
        <Text style={styles.lineText}>{compacts ?? (f.ctxCompactAuto ? m.ctx_compacts_auto() : '')}</Text>
        {editable ? <TextButton label={limitOpen ? m.compact_limit_close() : m.compact_limit_change()}
          onPress={() => { setLimitOpen(!limitOpen); setPicked(undefined); }} /> : null}
      </View>
    ) : null}
    {editable && limitOpen ? <Reveal><CompactLimitEditor key={serverId} short serverId={serverId} contextK={contextK} onPick={setPicked} /></Reveal> : null}
  </SettingsCard>;
}

function Reveal({ children }: { children: ReactNode }) {
  const reduced = useReducedMotion();
  return <Animated.View entering={reduced ? undefined : FadeIn.duration(200)} exiting={reduced ? undefined : FADE_OUT} style={styles.reveal}>{children}</Animated.View>;
}

function QuotaTile({ quota }: { quota: UsageWindow }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const pct = clamp(quota.pct);
  const grown = useSharedValue(reduced ? 1 : 0);
  useEffect(() => { grown.value = reduced ? 1 : withDelay(120, withTiming(1, { duration: 500, easing: EASE_OUT })); }, [grown, reduced]);
  const bar = useAnimatedStyle(() => ({ transform: [{ scaleX: grown.value }] }));
  return <View style={styles.quota}><SettingsCard order={1}>
    <Text style={styles.small}>{QUOTA[quota.key]()}</Text>
    <Text style={styles.quotaPct}>{Math.round(pct)}<Text style={styles.quotaUnit}>%</Text></Text>
    <View style={styles.track}><Animated.View style={[styles.bar, { width: `${pct}%`, backgroundColor: contextColor(theme, pct, null, theme.tokens.status.success) }, bar]} /></View>
    {quota.reset ? <Text style={styles.small}>{backIn(quota.reset)}</Text> : null}
  </SettingsCard></View>;
}

const styles = StyleSheet.create((theme) => ({
  inner: { paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[1], paddingBottom: theme.base.space[6], gap: theme.base.space[3] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  grow: { flex: 1, minWidth: 0 },
  sub: { fontSize: theme.base.text.xs, lineHeight: 19, color: theme.tokens.text.secondary },
  small: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  context: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[4] },
  room: { marginBottom: theme.base.space[1], fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  line: { minHeight: 44, marginTop: theme.base.space[3], paddingTop: theme.base.space[1], flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3],
    borderTopWidth: 1, borderColor: theme.tokens.border.subtle },
  lineText: { flex: 1, fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  reveal: { paddingTop: theme.base.space[2] },
  quotas: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[3] },
  quota: { flexGrow: 1, flexBasis: '40%' },
  quotaPct: { marginTop: theme.base.space[0.5], marginBottom: theme.base.space[2], fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'], color: theme.tokens.text.primary },
  quotaUnit: { fontSize: theme.base.text.base, color: theme.tokens.text.secondary },
  track: { height: 10, marginBottom: theme.base.space[2], overflow: 'hidden', borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.fillSubtle },
  bar: { height: '100%', borderRadius: theme.base.radius.full, transformOrigin: 'left' },
  numbers: { flexDirection: 'row', flexWrap: 'wrap', rowGap: theme.base.space[4], columnGap: theme.base.space[3] },
  number: { flexGrow: 1, flexBasis: '40%', flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  numberValue: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'], color: theme.tokens.text.primary },
  row: { flexDirection: 'row', justifyContent: 'space-between', alignItems: 'flex-start', gap: theme.base.space[3], paddingVertical: theme.base.space[1.5] },
  rowLabel: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  rowValue: { flexShrink: 1, textAlign: 'right', fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary },
  raw: { fontSize: theme.base.text.xs, fontFamily: theme.base.fontMono, color: theme.tokens.text.secondary },
  link: { minHeight: 54, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], borderRadius: theme.base.radius.lg, borderCurve: 'continuous', backgroundColor: theme.tokens.fillSubtle },
  linkText: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  pressed: { transform: [{ scale: 0.97 }] },
}));
