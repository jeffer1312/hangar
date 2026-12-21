import { useEffect, useState, type ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import Svg, { Circle, Defs, Line, LinearGradient, Polygon, Polyline, Rect, Stop } from 'react-native-svg';
import { useUnistyles } from 'react-native-unistyles';
import { Aquecendo, DAY, cashFormatter, fetchCostsWeekForServer, friendlyCount, intlLocale, motivoDoServidor, shareText, spendRows, tokensText, weekPace, weekSeries, type CostsWeek, type CostsWeekAccount, type Server, type SpendKind } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { RADIUS, SPACE } from '../../theme/scale';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { useTourAnchor } from '../tour/TourAnchor';
import { GrowFill, Panel, Ring } from './CostsVisuals';
import { Action, Copy, number } from './ReportUI';

type Load = { status: 'loading' } | { status: 'warming' } | { status: 'error'; message: string } | { status: 'ok'; data: CostsWeek };
type Cash = (usd: number) => string;

function span(secs: number): string {
  const hours = Math.max(0, Math.round(secs / 3600));
  return hours >= 24 ? m.custos_limite_dias_horas({ d: Math.floor(hours / 24), h: hours % 24 }) : m.custos_limite_horas({ h: Math.max(1, hours) });
}

const date = (secs: number) => new Date(secs * 1000);
const weekday = (secs: number) => date(secs).toLocaleDateString(intlLocale(), { weekday: 'short' }).replace(/\.$/, '');
const dayMonth = (secs: number) => `${weekday(secs)} ${date(secs).toLocaleDateString(intlLocale(), { day: '2-digit', month: '2-digit' })}`;
const clock = (secs: number) => date(secs).toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' });
const dayAndTime = (secs: number) => m.custos_limite_dia_hora({ dia: dayMonth(secs), hora: clock(secs) });
// Hora já decidida por quem chama: cheia vira "~22h" ("~10 PM"); fora da hora cheia, com os minutos.
function roughHour(secs: number): string {
  if (secs % 3600 !== 0) return clock(secs);
  const text = date(secs).toLocaleTimeString(intlLocale(), { hour: 'numeric' });
  return /^\d+$/.test(text) ? `${text}h` : text;
}
function relativeDay(secs: number, now: number): string {
  const day = (value: number) => { const d = date(value); return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime(); };
  const diff = Math.round((day(secs) - day(now)) / (DAY * 1000));
  return diff === 0 ? m.custos_limite_hoje() : diff === 1 ? m.custos_limite_amanha() : dayMonth(secs);
}

const sourceName = (provider: string) => provider === 'claude' ? m.custos_claude_code() : provider === 'codex' ? 'Codex' : provider;
export const weekAccountName = (account: CostsWeekAccount) => account.label || sourceName(account.provedor);

function useTone(pct: number) {
  const { theme } = useUnistyles();
  return pct >= 80 ? theme.tokens.status.error : pct >= 50 ? theme.tokens.status.warning : theme.tokens.status.success;
}

function IconBox({ name, color }: { name: IconName; color: string }) {
  return <View style={{ width: 36, height: 36, borderRadius: RADIUS.md, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(color, 0.18) }}><Icon name={name} size={18} color={color} /></View>;
}

function Small({ children, color }: { children: ReactNode; color?: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Text style={{ color: color ?? c.muted, fontSize: theme.base.text.xxs }}>{children}</Text>;
}

function Big({ children, color }: { children: ReactNode; color?: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Text numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.7} style={{ color: color ?? c.text, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{children}</Text>;
}

function Tile({ children, tone, wide = false }: { children: ReactNode; tone?: string; wide?: boolean }) {
  const c = useSettingsColors();
  return <View accessible style={{ flexGrow: 1, flexBasis: wide ? '100%' : '45%', minWidth: 150, flexDirection: 'row', alignItems: 'center', gap: SPACE[3], padding: SPACE[3],
    borderRadius: RADIUS.lg, backgroundColor: tone ? withAlpha(tone, 0.1) : c.inset, borderWidth: 1, borderColor: tone ? withAlpha(tone, 0.35) : 'transparent' }}>{children}</View>;
}

function Expand({ title, children }: { title: string; children: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [open, setOpen] = useState(false);
  return <View>
    <Pressable accessibilityRole="button" accessibilityLabel={title} accessibilityState={{ expanded: open }} onPress={() => { haptic.selection(); setOpen(!open); }}
      style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
      <Icon name={open ? 'ChevronDown' : 'ChevronRight'} size={16} color={c.muted} />
      <Text style={{ color: c.text, fontSize: theme.base.text.sm }}>{title}</Text>
    </Pressable>
    {open && children}
  </View>;
}

const TODAY_LABEL = 80;

function WeekChart({ account, now, color, full, final }: { account: CostsWeekAccount; now: number; color: string; full: number | null; final: number | null }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [width, setWidth] = useState(300);
  const height = 120;
  const pad = 10;
  const { points, sparse } = weekSeries(account, now);
  const length = Math.max(1, account.reset_ts - account.inicio_ts);
  const x = (ts: number) => Math.max(0, Math.min(1, (ts - account.inicio_ts) / length)) * width;
  const y = (pct: number) => pad + (1 - Math.max(0, Math.min(100, pct)) / 100) * (height - 2 * pad);
  const line = points.map(([ts, pct]) => `${x(ts)},${y(pct)}`).join(' ');
  const [lastTs, lastPct] = points[points.length - 1];
  const end = full !== null ? { x: x(full), y: y(100) } : final !== null ? { x: width, y: y(final) } : null;
  const today = { x: x(lastTs), y: y(lastPct) };
  const days = Array.from({ length: 7 }, (_, index) => account.inicio_ts + index * DAY);
  const gradient = `weekArea-${account.id.replace(/[^A-Za-z0-9_-]/g, '_')}`;
  const label = [m.custos_limite_grafico_hoje({ pct: number(account.pct) }), full !== null ? m.custos_limite_grafico_sem_cota({ tempo: span(account.reset_ts - full) }) : null].filter(Boolean).join('. ');
  return <View style={{ gap: SPACE[1] }}>
    <View accessible accessibilityRole="image" accessibilityLabel={label} onLayout={(event) => setWidth(Math.max(1, event.nativeEvent.layout.width))} style={{ height }}>
      <Svg width={width} height={height}>
        <Defs><LinearGradient id={gradient} x1="0" x2="0" y1="0" y2="1"><Stop offset="0" stopColor={color} stopOpacity={0.35} /><Stop offset="1" stopColor={color} stopOpacity={0} /></LinearGradient></Defs>
        {full !== null && <Rect x={x(full)} y={0} width={Math.max(0, width - x(full))} height={height} fill={theme.tokens.status.error} opacity={0.08} />}
        <Line x1={0} x2={width} y1={y(100)} y2={y(100)} stroke={c.borderStrong} strokeDasharray="4 5" />
        <Polygon points={`${x(points[0][0])},${height - pad} ${line} ${today.x},${height - pad}`} fill={`url(#${gradient})`} />
        <Polyline points={line} fill="none" stroke={color} strokeWidth={3} strokeLinejoin="round" />
        {end && <Line x1={today.x} y1={today.y} x2={end.x} y2={end.y} stroke={color} strokeWidth={3} strokeDasharray="6 5" />}
        {full !== null && <Circle cx={x(full)} cy={y(100)} r={5} fill={theme.tokens.status.error} />}
        <Circle cx={today.x} cy={today.y} r={6} fill={color} stroke={c.text} strokeOpacity={0.2} strokeWidth={3} />
      </Svg>
      <View pointerEvents="none" style={{ position: 'absolute', top: y(100) + SPACE[1], left: SPACE[1] }}><Small>100%</Small></View>
      {/* À direita e abaixo do ponto fica livre: a curva vem da esquerda e a projeção sobe. Sem espaço, vai para cima e à esquerda. */}
      <View pointerEvents="none" style={today.x + SPACE[2] + TODAY_LABEL <= width
        ? { position: 'absolute', top: Math.min(today.y + SPACE[1], height - 18), left: today.x + SPACE[2] }
        : { position: 'absolute', top: Math.max(0, today.y - SPACE[2] - 16), left: Math.max(0, today.x - TODAY_LABEL - SPACE[1]) }}>
        <Text style={{ color: c.text, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.bold }}>{m.custos_limite_grafico_hoje({ pct: number(account.pct) })}</Text>
      </View>
      {/* Faixa estreita (acaba perto da renovação): o texto não cabe; o ponto e a faixa bastam, e a leitura de tela o diz. */}
      {full !== null && width - x(full) >= 100 && <View pointerEvents="none" style={{ position: 'absolute', top: height / 2 - SPACE[2], left: x(full) + SPACE[2], right: SPACE[1] }}>
        <Small color={theme.tokens.status.error}>{m.custos_limite_grafico_sem_cota({ tempo: span(account.reset_ts - full) })}</Small>
      </View>}
    </View>
    <View style={{ flexDirection: 'row' }}>{days.map((ts) => <Text key={ts} numberOfLines={1} style={{ flex: 1, color: c.muted, fontSize: theme.base.text.xxxs }}>
      {`${weekday(ts)} ${date(ts).toLocaleDateString(intlLocale(), { day: '2-digit' })}`}
    </Text>)}</View>
    {sparse && <Small>{m.custos_limite_grafico_poucos()}</Small>}
  </View>;
}

/** Cartão principal: quanto sobra, quando acaba, quando renova e a curva da semana. */
/** A faixa do período "desde a renovação": de qual conta e desde quando, com o X que volta aos 7 dias. */
export function RenewalBanner({ label, start, onBack }: { label: string; start: number; onBack?: () => void }) {
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  return <View style={{ gap: SPACE[1], padding: SPACE[3], borderRadius: RADIUS.lg, borderWidth: 1, borderColor: withAlpha(sc.accent, 0.35), backgroundColor: withAlpha(sc.accent, 0.1) }}>
    <Text style={{ color: sc.text, fontSize: theme.base.text.sm }}><Text style={{ fontWeight: theme.base.weight.semibold }}>{label}</Text>{` ${m.custos_renovacao_desde({ quando: dayAndTime(start) })}`}</Text>
    <Copy muted>{m.custos_renovacao_faixa_pe()}</Copy>
    <View style={{ alignSelf: 'flex-start' }}><Action label={m.custos_renovacao_voltar()} icon="X" onPress={onBack ?? (() => {})} /></View>
  </View>;
}

function RenewalAction({ account, onRenewal, anchored }: { account: CostsWeekAccount; onRenewal: (account: CostsWeekAccount) => void; anchored: boolean }) {
  const anchor = useTourAnchor(anchored ? 'costs-week-renewal' : null);
  return <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false} style={{ alignSelf: 'flex-start' }}>
    <Action label={m.custos_limite_ver_desde()} icon="Search" onPress={() => { haptic.selection(); onRenewal(account); }} />
  </View>;
}

export function WeekSummary({ account, now, machines, onRenewal, anchored = false }: { account: CostsWeekAccount; now: number; machines: string; onRenewal?: (account: CostsWeekAccount) => void; anchored?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const tone = useTone(account.pct);
  const pace = weekPace(account, now);
  const source = sourceName(account.provedor);
  const rate = pace.rate === null ? '' : number(pace.rate);
  // Dia e hora saem do mesmo instante; o arredondamento à hora cheia nunca passa da renovação.
  const rounded = pace.full === null ? 0 : Math.round(pace.full / 3600) * 3600;
  const fullAt = pace.full !== null && rounded >= account.reset_ts ? pace.full : rounded;
  return <Panel title={m.custos_limite_conta({ conta: account.label || source })} icon="Gauge">
    <View style={{ alignSelf: 'flex-start', paddingHorizontal: SPACE[2], paddingVertical: SPACE[0.5], borderRadius: RADIUS.full, backgroundColor: c.hover }}>
      <Small>{`${source} · ${machines}`}</Small>
    </View>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[3] }}>
      <Tile wide>
        <Ring fraction={account.pct / 100} color={tone} value={`${number(account.pct)}%`} label={m.custos_limite_usado()} />
        <View style={{ flex: 1, gap: SPACE[0.5] }}>
          <Small>{m.custos_limite_livre()}</Small>
          <Big>{`${number(Math.max(0, 100 - account.pct))}%`}</Big>
          <Small>{m.custos_limite_livre_pe()}</Small>
        </View>
      </Tile>
      {account.pct >= 100 ? <Tile tone={theme.tokens.status.error}>
        <IconBox name="Hourglass" color={theme.tokens.status.error} />
        <View style={{ flex: 1, gap: SPACE[0.5] }}>
          <Small>{m.custos_limite_acabou_titulo()}</Small>
          <Big color={theme.tokens.status.warning}>{m.custos_limite_acabou()}</Big>
          <Small>{m.custos_limite_acabou_pe()}</Small>
        </View>
      </Tile> : pace.full !== null ? <Tile tone={theme.tokens.status.error}>
        <IconBox name="Hourglass" color={theme.tokens.status.error} />
        <View style={{ flex: 1, gap: SPACE[0.5] }}>
          <Small>{m.custos_limite_acaba()}</Small>
          <Big color={theme.tokens.status.warning}>{m.custos_limite_quando({ dia: relativeDay(fullAt, now), hora: roughHour(fullAt) })}</Big>
          <Small>{m.custos_limite_acaba_pe({ dia: dayMonth(fullAt), pct: rate })}</Small>
        </View>
      </Tile> : <Tile>
        <IconBox name="Hourglass" color={c.muted} />
        <View style={{ flex: 1, gap: SPACE[0.5] }}>
          {pace.final === null ? <Small>{m.custos_limite_ritmo_cedo()}</Small> : <>
            <Small>{m.custos_limite_chega()}</Small>
            <Big>{`${number(pace.final)}%`}</Big>
            <Small>{m.custos_limite_chega_pe({ pct: rate })}</Small>
          </>}
        </View>
      </Tile>}
      <Tile>
        <IconBox name="RefreshCw" color={theme.tokens.status.success} />
        <View style={{ flex: 1, gap: SPACE[0.5] }}>
          <Small>{m.custos_limite_renova()}</Small>
          <Big>{m.custos_limite_em({ tempo: span(account.reset_ts - now) })}</Big>
          <Small>{dayAndTime(account.reset_ts)}</Small>
        </View>
      </Tile>
    </View>
    <WeekChart account={account} now={now} color={tone} full={pace.full} final={pace.final} />
    {onRenewal && <RenewalAction account={account} onRenewal={onRenewal} anchored={anchored} />}
  </Panel>;
}

const KIND: Record<SpendKind, { title: () => string; about: () => string; icon: IconName }> = {
  cache_write: { title: m.custos_limite_tipo_cache_escrito, about: m.custos_limite_tipo_cache_escrito_pe, icon: 'Save' },
  cache_read: { title: m.custos_limite_tipo_cache_lido, about: m.custos_limite_tipo_cache_lido_pe, icon: 'Recycle' },
  input: { title: m.custos_limite_tipo_novo, about: m.custos_limite_tipo_novo_pe, icon: 'PenLine' },
  output: { title: m.custos_limite_tipo_saida, about: m.custos_limite_tipo_saida_pe, icon: 'MessageSquare' },
};

function useKindColor() {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [output, cacheWrite, , cacheRead] = theme.tokens.chart;
  return (kind: SpendKind) => ({ cache_write: cacheWrite, cache_read: cacheRead, input: c.muted, output })[kind];
}

/** Para onde foi o uso: os quatro tipos de token em preço de API. */
export function WeekSpend({ account, cash }: { account: CostsWeekAccount; cash: Cash }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const color = useKindColor();
  const { total, rows } = spendRows(account.uso);
  const group = (output: boolean) => {
    const items = rows.filter((row) => row.output === output);
    if (!items.length) return null;
    return <View style={{ padding: SPACE[3], borderRadius: RADIUS.lg, backgroundColor: c.inset }}>
      <View style={{ flexDirection: 'row', alignItems: 'baseline', gap: SPACE[2], paddingBottom: SPACE[1] }}>
        <Text style={{ flex: 1, color: c.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold }}>
          {output ? m.custos_limite_grupo_saida() : m.custos_limite_grupo_entrada()}
          <Text style={{ color: c.muted, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.normal }}>{` · ${output ? m.custos_limite_grupo_saida_pe() : m.custos_limite_grupo_entrada_pe()}`}</Text>
        </Text>
        <Small>{cash(items.reduce((sum, row) => sum + row.cost, 0))}</Small>
      </View>
      {items.map((row, index) => <View key={row.kind} accessible style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3], paddingVertical: SPACE[2], borderTopWidth: index ? 1 : 0, borderColor: c.border }}>
        <IconBox name={KIND[row.kind].icon} color={color(row.kind)} />
        <View style={{ flex: 1, gap: SPACE[0.5] }}>
          <Text style={{ color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{KIND[row.kind].title()}</Text>
          <Small>{KIND[row.kind].about()}</Small>
          <View style={{ height: 6, marginTop: SPACE[1], borderRadius: RADIUS.xs, backgroundColor: c.hover, overflow: 'hidden' }}>
            <GrowFill percent={Math.max(0.5, row.share * 100)} color={color(row.kind)} height={6} delay={index * 80} />
          </View>
        </View>
        <View style={{ alignItems: 'flex-end', width: 110 }}>
          <Text style={{ color: c.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{cash(row.cost)}</Text>
          <Small>{tokensText(row.tokens)}</Small>
        </View>
      </View>)}
      {output && <View style={{ flexDirection: 'row', gap: SPACE[2], paddingTop: SPACE[2] }}>
        <Icon name="Lightbulb" size={14} color={c.muted} />
        <View style={{ flex: 1 }}><Small>{m.custos_limite_saida_dica()}</Small></View>
      </View>}
    </View>;
  };
  return <Panel title={m.custos_limite_onde_titulo()} icon="ChartPie">
    <View style={{ flexDirection: 'row', alignItems: 'flex-end', gap: SPACE[3] }}>
      <View style={{ flex: 1 }}><Small>{m.custos_limite_onde_pe({ inicio: dayAndTime(account.inicio_ts) })}</Small></View>
      <View style={{ alignItems: 'flex-end' }}><Big>{cash(total)}</Big><Small>{m.custos_limite_onde_total_pe()}</Small></View>
    </View>
    <View style={{ flexDirection: 'row', height: 14, borderRadius: RADIUS.sm, overflow: 'hidden', backgroundColor: c.hover }}>
      {rows.map((row) => <View key={row.kind} style={{ flexGrow: Math.max(row.share, 0.005), flexBasis: 0, backgroundColor: color(row.kind) }} />)}
    </View>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', columnGap: SPACE[4], rowGap: SPACE[1] }}>
      {rows.map((row) => <View key={row.kind} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
        <View style={{ width: 9, height: 9, borderRadius: RADIUS.xs, backgroundColor: color(row.kind) }} />
        <Small>{KIND[row.kind].title()}</Small>
        <Text style={{ color: c.text, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold }}>{shareText(row.share)}</Text>
      </View>)}
    </View>
    {(account.uso.unpriced ?? 0) > 0 && <Small>{m.custos_limite_sem_preco()}</Small>}
    {group(false)}
    {group(true)}
  </Panel>;
}

/** Quanto vale a cota: o que já foi usado dividido pela porcentagem. */
export function WeekWorth({ account, cash, now }: { account: CostsWeekAccount; cash: Cash; now: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { pct } = account;
  const { total, rows } = spendRows(account.uso);
  const pace = weekPace(account, now);
  const one = total / pct;
  const free = Math.max(0, 100 - pct);
  const perPoint = pace.rate === null ? null : DAY / pace.rate;
  const tile = (title: string, value: string, caption: string | null) => <View accessible style={{ flexGrow: 1, flexBasis: '45%', minWidth: 140, padding: SPACE[3], gap: SPACE[0.5], borderRadius: RADIUS.lg, backgroundColor: c.inset }}>
    <Small>{title}</Small><Big>{`≈ ${value}`}</Big>{caption && <Small>{caption}</Small>}
  </View>;
  const cell = (text: string, first = false) => <Text style={{ flex: first ? 1.3 : 1, textAlign: first ? 'left' : 'right', color: first ? c.muted : c.text, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{text}</Text>;
  return <Panel title={m.custos_limite_vale_titulo()} icon="Wallet">
    <Small>{m.custos_limite_vale_pe()}</Small>
    {pct < 5 ? <Copy muted>{m.custos_limite_pouco()}</Copy> : total <= 0 ? <Copy muted>{m.custos_limite_sem_preco()}</Copy> : <>
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[3] }}>
        {tile(m.custos_limite_vale_1(), cash(one), perPoint === null ? null : m.custos_limite_vale_1_pe({ tempo: perPoint < 3600 ? m.custos_limite_minutos({ m: Math.max(1, Math.round(perPoint / 60)) }) : span(perPoint) }))}
        {tile(m.custos_limite_vale_resta(), cash(one * free), m.custos_limite_vale_resta_pe({ pct: number(free), dia: dayMonth(account.reset_ts) }))}
        {tile(m.custos_limite_vale_100(), cash(one * 100), m.custos_limite_vale_100_pe())}
      </View>
      <Expand title={m.custos_limite_detalhe_tokens()}>
        <View style={{ flexDirection: 'row', gap: SPACE[2], paddingVertical: SPACE[1.5] }}>
          {cell('', true)}{[m.custos_limite_col_usado(), m.custos_limite_col_cada_1(), m.custos_limite_col_semana()].map((title) => <Text key={title} style={{ flex: 1, textAlign: 'right', color: c.muted, fontSize: theme.base.text.xxs }}>{title}</Text>)}
        </View>
        {rows.map((row) => <View key={row.kind} style={{ flexDirection: 'row', gap: SPACE[2], paddingVertical: SPACE[1.5], borderTopWidth: 1, borderColor: c.border }}>
          {cell(KIND[row.kind].title(), true)}{cell(friendlyCount(row.tokens).text)}{cell(friendlyCount(row.tokens / pct).text)}{cell(friendlyCount(row.tokens * 100 / pct).text)}
        </View>)}
      </Expand>
    </>}
    <Expand title={m.custos_limite_como_titulo()}><Small>{m.custos_limite_como({ pct: number(pct) })}</Small></Expand>
  </Panel>;
}

export function WeekAccount({ account, cash, now, machines, onRenewal, anchored }: { account: CostsWeekAccount; cash: Cash; now: number; machines: string; onRenewal?: (account: CostsWeekAccount) => void; anchored?: boolean }) {
  const { uso: u } = account;
  const used = u.input + u.output + u.cache_write + u.cache_read > 0;
  return <View style={{ gap: SPACE[3] }}>
    <WeekSummary account={account} now={now} machines={machines} onRenewal={onRenewal} anchored={anchored} />
    {used ? <><WeekSpend account={account} cash={cash} /><WeekWorth account={account} cash={cash} now={now} /></> : <Copy muted>{m.custos_limite_sem_uso()}</Copy>}
  </View>;
}

const machineState = (estado: string) => ({ fora: m.custos_limite_estado_fora(), sem_versao: m.custos_limite_estado_sem_versao(),
  aquecendo: m.custos_limite_estado_aquecendo() } as Record<string, string | undefined>)[estado] ?? m.custos_limite_estado_falhou();

/** O limite semanal vem da máquina ativa, que soma as outras do peers.json dela. */
export function WeekLimit({ server, rate, focused, onRenewal }: { server: Server | undefined; rate: number | null; focused: boolean; onRenewal?: (account: CostsWeekAccount) => void }) {
  const { theme } = useUnistyles();
  const [load, setLoad] = useState<Load>({ status: 'loading' });
  const [attempt, setAttempt] = useState(0);
  const anchor = useTourAnchor(server ? 'costs-week-limit' : null);
  useEffect(() => {
    if (!server || !focused) return;
    let alive = true;
    setLoad({ status: 'loading' });
    fetchCostsWeekForServer(server).then(
      (data) => { if (alive) setLoad({ status: 'ok', data }); },
      (error: unknown) => { if (alive) setLoad(error instanceof Aquecendo ? { status: 'warming' } : { status: 'error', message: motivoDoServidor(error) ?? m.native_network_error() }); },
    );
    return () => { alive = false; };
  }, [server, focused, attempt]);
  if (!server) return null;
  const now = Date.now() / 1000;
  const cash = cashFormatter(rate);
  const ok = load.status === 'ok' ? load.data.maquinas.filter((item) => item.estado === 'ok').length : 0;
  const machines = ok > 1 ? m.custos_limite_maquinas({ n: ok }) : m.custos_limite_maquina_uma();
  const left = load.status === 'ok' ? load.data.maquinas.filter((item) => item.estado !== 'ok').map((item) => `${item.id} (${machineState(item.estado)})`) : [];
  const accounts = load.status === 'ok' ? load.data.contas : [];
  return <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false} style={{ gap: SPACE[3] }}>
    {!accounts.length && <Panel title={m.custos_limite_titulo()} icon="Gauge">
      {load.status === 'loading' && <Copy muted>{m.custos_limite_carregando()}</Copy>}
      {load.status === 'warming' && <><Copy muted>{m.custos_limite_aquecendo()}</Copy><Action label={m.config_server_tentar_de_novo()} onPress={() => setAttempt((n) => n + 1)} /></>}
      {load.status === 'error' && <><Text style={{ color: theme.tokens.status.warning, fontSize: theme.base.text.sm }}>{load.message}</Text><Action label={m.config_server_tentar_de_novo()} onPress={() => setAttempt((n) => n + 1)} /></>}
      {load.status === 'ok' && <Copy muted>{m.custos_limite_vazio()}</Copy>}
    </Panel>}
    {accounts.map((account, index) => <WeekAccount key={account.id} account={account} cash={cash} now={now} machines={machines} onRenewal={onRenewal} anchored={index === 0} />)}
    {left.length > 0 && <Copy muted>{m.custos_limite_fora({ maquinas: left.join(', ') })}</Copy>}
  </View>;
}
