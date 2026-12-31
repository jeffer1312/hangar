import { memo, useEffect, useState, type ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { Easing, useAnimatedProps, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import Svg, { Circle, Defs, G, Line, Polygon, Polyline, RadialGradient, Rect, Stop } from 'react-native-svg';
import { useUnistyles } from 'react-native-unistyles';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { GrowFill } from '../usage/CostsVisuals';
import { useSettingsColors, withAlpha } from '../config/colors';
import { hexParaRgb, providerName, type Provider, type StatusSessionUse, type StatusPcBlock, type StatusHostBlock, type StatusGlow, type StatusPoint } from '@hangar/core';
import { HangarMark } from '../../ui/HangarMark';
import { INK, MONO, RADIUS, SPACE } from '../../theme/scale';
import { BANDS, bandName, bandsOf, bytes, duration, isHot, num, pct, since, stateText } from './format';
import * as m from '@hangar/core/src/paraglide/messages';

export function Block({ title, hint, right, children }: { title: string; hint?: string; right?: ReactNode; children: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={{ paddingTop: SPACE[2], gap: SPACE[2], borderTopColor: c.border, borderTopWidth: 1 }}>
    <View style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', flexWrap: 'wrap', gap: SPACE[1] }}>
      <Text accessibilityRole="header" style={{ color: c.text, ...theme.type.control }}>{title}</Text>
      {right}
    </View>
    {hint ? <Text style={{ color: c.muted, ...theme.type.caption }}>{hint}</Text> : null}
    {children}
  </View>;
}

export function Chip({ text, tone, icon }: { text: string; tone?: 'bad' | 'ok'; icon?: IconName }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const color = tone === 'bad' ? theme.tokens.status.error : c.muted;
  return <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1], paddingHorizontal: SPACE[2], paddingVertical: SPACE[1],
    borderRadius: RADIUS.full, borderWidth: 1, borderColor: tone === 'bad' ? withAlpha(color, 0.4) : c.border,
    backgroundColor: tone === 'bad' ? withAlpha(color, 0.1) : 'transparent' }}>
    {icon ? <Icon name={icon} size={13} color={tone === 'ok' ? theme.tokens.status.success : color} /> : null}
    <Text style={{ color, fontSize: theme.base.text.xxs }}>{text}</Text>
  </View>;
}

export function Chips({ children }: { children: ReactNode }) {
  return <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[1.5] }}>{children}</View>;
}

export function Legend({ items }: { items: { label: string; color: string; extra?: string; shape?: 'dot' | 'diamond' }[] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={{ flexDirection: 'row', flexWrap: 'wrap', columnGap: SPACE[3], rowGap: SPACE[1] }}>
    {items.map((item) => <View key={item.label} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
      <View style={{ width: 8, height: 8, backgroundColor: item.color, borderRadius: item.shape === 'dot' ? RADIUS.full : 2,
        transform: item.shape === 'diamond' ? [{ rotate: '45deg' }] : undefined }} />
      <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{item.label}</Text>
      {item.extra ? <Text style={{ color: c.text, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold }}>{item.extra}</Text> : null}
    </View>)}
  </View>;
}

/** Índice tocado pela posição; toque sem posição (leitor de tela, teste) fica no último. */
function touched(locationX: number | undefined, toIndex: (x: number) => number, last: number): number {
  return typeof locationX === 'number' && Number.isFinite(locationX) ? Math.max(0, Math.min(last, toIndex(locationX))) : last;
}

/** Minutos entre o ponto e o último, pelo horário: um minuto que o amostrador perdeu não entra na série. */
export function minutesBefore(points: StatusPoint[], i: number, last: number): number {
  const gap = Date.parse(points[last].ts) - Date.parse(points[i].ts);
  return Number.isFinite(gap) ? Math.max(0, Math.round(gap / 60_000)) : last - i;
}

/** Deslizar para cima ou para baixo no leitor de tela anda um ponto; começa no último. */
const STEP_ACTIONS = [{ name: 'increment' }, { name: 'decrement' }];
function stepped(action: string, current: number, last: number): number | null {
  if (action === 'increment') return Math.min(last, current + 1);
  if (action === 'decrement') return Math.max(0, current - 1);
  return null;
}

/**
 * Curva da última hora: área, linha da média e o ponto de agora; o toque mostra o minuto escolhido.
 * A escolha guarda o `ts` do ponto: o retrato seguinte desloca a série e o índice apontaria outro minuto.
 */
export const Sparkline = memo(function Sparkline({ points, color, format, label }: { points: StatusPoint[]; color: string; format: (v: number, ago: number) => string; label: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [width, setWidth] = useState(140);
  const [pickedTs, setPickedTs] = useState<string | null>(null);
  const height = 46;
  if (points.length < 2) return <View style={{ height }} />;
  const values = points.map((p) => p.v);
  const found = pickedTs === null ? -1 : points.findIndex((p) => p.ts === pickedTs);
  const picked = found >= 0 ? found : null;
  const min = Math.min(...values) * 0.92;
  const max = Math.max(...values) * 1.05 || 1;
  const x = (i: number) => i / (values.length - 1) * width;
  const y = (v: number) => height - (max === min ? 0.5 : (v - min) / (max - min)) * height;
  const line = values.map((v, i) => `${x(i)},${y(v)}`).join(' ');
  const avg = values.reduce((a, b) => a + b, 0) / values.length;
  const last = values.length - 1;
  const current = picked ?? last;
  const pick = (i: number | null) => setPickedTs(i === null ? null : points[i].ts);
  return <View style={{ gap: SPACE[1] }}>
    <Pressable accessibilityRole="adjustable" accessibilityLabel={label} hitSlop={SPACE[1]}
      accessibilityValue={{ text: format(values[current], minutesBefore(points, current, last)) }}
      accessibilityActions={STEP_ACTIONS}
      onAccessibilityAction={(e) => { const i = stepped(e.nativeEvent.actionName, current, last); if (i !== null) pick(i); }}
      onLayout={(e) => setWidth(Math.max(1, e.nativeEvent.layout.width))}
      onPress={(e) => {
        const i = touched(e.nativeEvent?.locationX, (px) => Math.round(px / width * last), last);
        haptic.selection();
        pick(picked === i ? null : i);
      }}
      style={{ height }}>
      <Svg width={width} height={height}>
        <Line x1={0} x2={width} y1={y(avg)} y2={y(avg)} stroke={c.borderStrong} strokeWidth={1} />
        <Polygon points={`0,${height} ${line} ${width},${height}`} fill={color} fillOpacity={0.12} />
        <Polyline points={line} fill="none" stroke={color} strokeWidth={2} strokeLinejoin="round" />
        {picked !== null ? <Line x1={x(picked)} x2={x(picked)} y1={0} y2={height} stroke={c.faint} strokeWidth={1} /> : null}
        <Circle cx={x(current)} cy={y(values[current])} r={4} fill={color} />
      </Svg>
    </Pressable>
    <Text numberOfLines={1} style={{ color: c.faint, fontSize: theme.base.text.xxxs }}>
      {picked !== null ? format(values[picked], minutesBefore(points, picked, last)) : ' '}
    </Text>
  </View>;
});

/** `key` identifica a hora entre retratos (o início dela); `hour` é o rótulo. */
export interface HourColumn { key: string; hour: string; slow: number; errors: number }

/** 24 colunas por hora: lentas embaixo, erros em cima; o toque mostra a hora. */
export const HourColumns = memo(function HourColumns({ hours, label, describe }: { hours: HourColumn[]; label: string; describe: (h: HourColumn) => string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [width, setWidth] = useState(300);
  const [pickedKey, setPickedKey] = useState<string | null>(null);
  const height = 70;
  const n = Math.max(1, hours.length);
  const max = Math.max(3, ...hours.map((h) => h.slow + h.errors));
  const step = width / n;
  const bar = Math.min(step * 0.6, 14);
  const ticks = hours.map((h, i) => ({ h, i })).filter(({ i }) => i % 6 === 0);
  const found = pickedKey === null ? -1 : hours.findIndex((h) => h.key === pickedKey);
  const picked = found >= 0 ? found : null;
  const last = n - 1;
  const current = picked ?? last;
  const pick = (i: number | null) => setPickedKey(i === null ? null : hours[i]?.key ?? null);
  return <View style={{ gap: SPACE[1] }}>
    <Pressable accessibilityRole="adjustable" accessibilityLabel={label}
      accessibilityValue={hours[current] ? { text: describe(hours[current]) } : undefined}
      accessibilityActions={STEP_ACTIONS}
      onAccessibilityAction={(e) => { const i = stepped(e.nativeEvent.actionName, current, last); if (i !== null) pick(i); }}
      onLayout={(e) => setWidth(Math.max(1, e.nativeEvent.layout.width))}
      onPress={(e) => {
        const i = touched(e.nativeEvent?.locationX, (px) => Math.floor(px / step), last);
        haptic.selection();
        pick(picked === i ? null : i);
      }}
      style={{ height }}>
      <Svg width={width} height={height}>
        {[0.5, 0].map((f) => <Line key={f} x1={0} x2={width} y1={height * f} y2={height * f} stroke={c.border} strokeWidth={1} />)}
        <Line x1={0} x2={width} y1={height} y2={height} stroke={c.borderStrong} strokeWidth={1} />
        {picked !== null ? <Rect x={picked * step} y={0} width={step} height={height} fill={c.hover} /> : null}
        {hours.map((h, i) => {
          const hs = h.slow / max * height;
          const he = h.errors / max * height;
          const left = i * step + (step - bar) / 2;
          return [
            hs > 0 ? <Rect key={`s${i}`} x={left} y={height - hs} width={bar} height={hs} rx={3} fill={theme.tokens.status.warning} /> : null,
            he > 0 ? <Rect key={`e${i}`} x={left} y={height - hs - he - (hs > 0 ? 2 : 0)} width={bar} height={he} rx={3} fill={theme.tokens.status.error} /> : null,
          ];
        })}
      </Svg>
    </Pressable>
    <View style={{ height: theme.base.text.xxxs + SPACE[1] }}>
      {ticks.map(({ h, i }) => <Text key={i} style={{ position: 'absolute', left: i * step, color: c.faint, fontSize: theme.base.text.xxxs }}>{h.hour}</Text>)}
    </View>
    {picked !== null && hours[picked] ? <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{describe(hours[picked])}</Text> : null}
  </View>;
});

/** Medidor de uso: nome, trilho com a parte usada e "usado / total". */
export function Meter({ name, used, total }: { name: string; used: number; total: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const ratio = total > 0 ? used / total : 0;
  const text = `${bytes(used)} / ${bytes(total)}`;
  const label = m.status_host_meter({ name, pct: num(ratio * 100), used: bytes(used), total: bytes(total) });
  const color = ratio >= 0.9 ? theme.tokens.status.error : ratio >= 0.75 ? theme.tokens.status.warning : c.accent;
  // Com fonte grande os dois textos crescem e quebram linha; o trilho fica com o que sobra, sem sumir.
  return <View accessible accessibilityLabel={label} style={{ minHeight: 32, flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
    <Text style={{ minWidth: 72, flexShrink: 1, color: c.muted, fontSize: theme.base.text.xs }}>{name}</Text>
    <View style={{ flex: 1, minWidth: 48, height: 8, borderRadius: RADIUS.full, overflow: 'hidden', backgroundColor: withAlpha(color, 0.18) }}>
      <GrowFill percent={ratio * 100} color={color} height={8} />
    </View>
    <Text style={{ minWidth: 92, flexShrink: 1, textAlign: 'right', color: c.text, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{text}</Text>
  </View>;
}

function rgbOf(color: string): [number, number, number] | null {
  const hex = hexParaRgb(color);
  if (hex) return hex;
  const match = /^rgba?\((\d+),\s*(\d+),\s*(\d+)/.exec(color);
  return match ? [Number(match[1]), Number(match[2]), Number(match[3])] : null;
}

/** Texto legível sobre a fatia: escuro em cor clara, branco em cor escura. */
function inkOn(color: string): string {
  const rgb = rgbOf(color);
  if (!rgb) return INK.onAccent;
  const [r, g, b] = rgb.map((v) => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.4 ? DARK_INK : INK.onAccent;
}
const DARK_INK = 'rgba(0,0,0,0.85)';

/** Barra dividida alta: fatia com mais de 12% leva o próprio valor, alinhado à esquerda. */
export function SegBar({ label, items }: { label: string; items: { label: string; value: number; color: string; detail: string }[] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const total = items.reduce((sum, it) => sum + Math.max(0, it.value), 0);
  return <View accessible accessibilityRole="image" accessibilityLabel={`${label}: ${items.map((it) => `${it.label} ${it.detail}`).join(' · ')}`}
    style={{ flexDirection: 'row', height: 24, borderRadius: RADIUS.sm, overflow: 'hidden', backgroundColor: c.hover }}>
    {items.map((it, i) => {
      const share = total > 0 ? Math.max(0, it.value) / total : 0;
      // O espaçamento fica no texto: no Yoga o padding é largura mínima e uma fatia de 0% apareceria.
      return <View key={i} style={{ width: `${share * 100}%`, height: 24, justifyContent: 'center', backgroundColor: it.color }}>
        {share > 0.12 ? <Text numberOfLines={1} style={{ paddingHorizontal: SPACE[1.5], color: inkOn(it.color), fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold }}>{it.detail}</Text> : null}
      </View>;
    })}
  </View>;
}

/** Três barrinhas de sinal pela latência. */
export function Signal({ ms }: { ms: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const on = ms < 60 ? 3 : ms < 150 ? 2 : 1;
  return <View style={{ flexDirection: 'row', alignItems: 'flex-end', gap: 1 }}>
    {[5, 8, 11].map((h, i) => <View key={h} style={{ width: 3, height: h, borderRadius: 1, backgroundColor: i < on ? theme.tokens.status.success : c.borderStrong }} />)}
  </View>;
}

export function Mono({ children, color }: { children: ReactNode; color?: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Text style={{ fontFamily: MONO, color: color ?? c.text, fontSize: theme.base.text.xxs }}>{children}</Text>;
}

/** Botão de ação dos cartões de erro e parado: 44 pt, ícone e texto. */
export function ActionButton({ label, icon, onPress, primary }: { label: string; icon: IconName; onPress: () => void; primary?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const ink = primary ? theme.ink.onAction : c.text;
  return <Pressable accessibilityRole="button" accessibilityLabel={label} onPress={() => { haptic.selection(); onPress(); }}
    style={({ pressed }) => ({ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5], paddingHorizontal: SPACE[3],
      borderRadius: RADIUS.sm, borderWidth: 1, borderColor: primary ? 'transparent' : c.borderStrong,
      backgroundColor: primary ? (pressed ? withAlpha(c.accent, 0.85) : c.accent) : pressed ? c.hover : 'transparent' })}>
    <Icon name={icon} size={15} color={ink} />
    <Text style={{ color: ink, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium }}>{label}</Text>
  </Pressable>;
}

/**
 * Hangar violeta, Agentes laranja e o resto cinza, fixas fora do destaque do tema e opacas: os arcos se cobrem
 * nas pontas, e cor translúcida somaria até o branco. As mesmas do nativo (`pulse_view::band_colors`).
 */
const BAND_COLORS = {
  dark: { hangar: '#7c7ff0', agents: '#d95926', rest: '#56565c' },
  light: { hangar: '#5b5fd6', agents: '#eb6834', rest: '#bcbcc3' },
} as const;

/** Cores das três faixas, as mesmas no ícone, no painel, na tela e no nativo. */
export function useBandColors(): { hangar: string; agents: string; rest: string } {
  return useSettingsColors().dark ? BAND_COLORS.dark : BAND_COLORS.light;
}

/** As outras séries do nativo (`costs::chart` 3 e 4): verde e âmbar, fixas como as faixas. */
const SERIES = { dark: { green: '#199e70', amber: '#c98500' }, light: { green: '#1baf7a', amber: '#eda100' } } as const;

/** Cores de série da tela (tipos de sessão, partes do Hangar), as mesmas do nativo (`status::view::series`). */
export function useSeriesColors(): { accent: string; green: string; amber: string; muted: string } {
  const c = useSettingsColors();
  return { accent: c.accent, ...(c.dark ? SERIES.dark : SERIES.light), muted: c.muted };
}

/** As faixas na ordem dos anéis, prontas para o `RingArcs`; sem valor, a faixa fica vazia. */
export const bandParts = (values: readonly number[] | undefined, colors: ReturnType<typeof useBandColors>) =>
  BANDS.map((b, i) => ({ value: values?.[i] ?? 0, color: colors[b] }));

/** Cor de cada estado do brilho: o ícone, a animação e o painel. */
export function useGlowColors(): Record<StatusGlow, string> {
  const { theme } = useUnistyles();
  return { bad: theme.tokens.status.error, warn: theme.tokens.status.warning, ok: theme.tokens.status.success };
}

const AnimatedCircle = Animated.createAnimatedComponent(Circle);
// O mesmo tempo do RING_FILL do nativo: anda só quando o dado muda.
const RING_FILL = { duration: 500, easing: Easing.out(Easing.cubic) };

/** Arco de 0 até `to` (fração da volta); só o `strokeDashoffset` anima, na thread de UI. */
function Arc({ cx, r, width, color, to }: { cx: number; r: number; width: number; color: string; to: number }) {
  const reduced = useReducedMotion();
  const length = 2 * Math.PI * r;
  const shown = useSharedValue(reduced ? to : 0);
  useEffect(() => { shown.value = reduced ? to : withTiming(to, RING_FILL); }, [to, reduced, shown]);
  const props = useAnimatedProps(() => ({ strokeDashoffset: length * (1 - shown.value) }));
  return <AnimatedCircle cx={cx} cy={cx} r={r} fill="none" stroke={color} strokeWidth={width} strokeDasharray={`${length} ${length}`} animatedProps={props} />;
}

/**
 * Anel em faixas, a partir do topo: cada arco vai do zero até a soma das faixas até ele e o de baixo
 * é desenhado primeiro. Assim cada um anima sozinho, sem girar o desenho.
 */
export function RingArcs({ cx, r, width, parts }: { cx: number; r: number; width: number; parts: { value: number; color: string }[] }) {
  const c = useSettingsColors();
  let sum = 0;
  const ends = parts.map((p) => (sum = Math.min(1, sum + Math.max(0, p.value))));
  return <G rotation={-90} origin={`${cx}, ${cx}`}>
    <Circle cx={cx} cy={cx} r={r} fill="none" stroke={withAlpha(c.text, 0.09)} strokeWidth={width} />
    {/* Arco vazio fica fora: com traço de comprimento zero o Android ainda pinta um ponto no topo. */}
    {parts.map((p, i) => ({ p, i })).reverse().filter(({ i }) => ends[i] > 0).map(({ p, i }) => <Arc key={i} cx={cx} r={r} width={width} color={p.color} to={ends[i]} />)}
  </G>;
}

/** Minigráfico sem toque, de uma série crua (CPU por rodada). */
export const MiniSpark = memo(function MiniSpark({ values, color, width, height, max, stretch }: { values: number[]; color: string; width: number; height: number; max?: number; stretch?: boolean }) {
  if (values.length < 2) return <View style={{ height }} />;
  const top = max ?? (Math.max(...values) * 1.15 || 1);
  const x = (i: number) => i / (values.length - 1) * width;
  const y = (v: number) => height - Math.min(1, v / top) * (height - 2) - 1;
  const line = values.map((v, i) => `${x(i)},${y(v)}`).join(' ');
  return <Svg width={stretch ? '100%' : width} height={height} viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none">
    {[0.25, 0.5, 0.75].map((f) => <Line key={f} x1={0} x2={width} y1={f * height} y2={f * height} stroke={color} strokeOpacity={0.18} strokeDasharray="2 3" />)}
    <Polygon points={`0,${height} ${line} ${width},${height}`} fill={color} fillOpacity={0.18} />
    <Polyline points={line} fill="none" stroke={color} strokeWidth={1.5} strokeLinejoin="round" />
  </Svg>;
});

/** O relógio atualiza só o botão, sem reler o servidor nem redesenhar as sessões. */
export function StatusRefresh({ generatedAt, busy, onPress }: { generatedAt?: string; busy?: boolean; onPress: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [, tick] = useState(0);
  useEffect(() => {
    if (!generatedAt || busy) return;
    const timer = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(timer);
  }, [generatedAt, busy]);
  const age = Date.now() - Date.parse(generatedAt ?? '');
  const label = busy ? m.status_loading() : !Number.isFinite(age) || age < 0 ? m.status_refresh() : age < 1000 ? m.status_updated_now()
    : m.status_updated_ago({ time: age < 60_000 ? m.status_updated_seconds({ n: String(Math.floor(age / 1000)) }) : duration(age) });
  return <Pressable accessibilityRole="button" accessibilityLabel={m.status_refresh()} accessibilityValue={{ text: label }}
    accessibilityState={{ busy, disabled: busy }} disabled={busy} onPress={() => { haptic.selection(); onPress(); }}
    style={{ minHeight: 44, minWidth: 44, flexDirection: 'row', alignItems: 'center', justifyContent: 'flex-end', gap: SPACE[1] }}>
    <Icon name="RefreshCw" size={15} color={c.muted} />
    <Text style={{ color: c.muted, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{label}</Text>
  </Pressable>;
}

export function Track({ value, color, height = 6 }: { value: number; color: string; height?: number }) {
  const c = useSettingsColors();
  return <View style={{ height, borderRadius: RADIUS.full, overflow: 'hidden', backgroundColor: withAlpha(c.text, 0.1) }}>
    <View style={{ height, width: `${Math.max(0, Math.min(100, value))}%`, minWidth: value > 0 ? 2 : 0, borderRadius: RADIUS.full, backgroundColor: color }} />
  </View>;
}

/** A mesma legenda serve às barras do resumo e aos anéis da visão geral. */
export function GroupTable({ host, pc, compact }: { host: StatusHostBlock; pc: StatusPcBlock; compact?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [expanded, setExpanded] = useState(false);
  const colors = useBandColors();
  const bands = bandsOf({ host, pc });
  const number = (value: string, color = c.text) => <Text adjustsFontSizeToFit minimumFontScale={0.8} numberOfLines={1}
    style={{ flex: 1, color, textAlign: 'right', fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] }}>{value}</Text>;
  const bar = (parts: number[]) => <View style={{ flex: 1, paddingLeft: SPACE[2] }}>
    <View style={{ flexDirection: 'row', height: 5, overflow: 'hidden', backgroundColor: c.border, borderRadius: RADIUS.full }}>
      {BANDS.map((b, i) => <View key={b} style={{ backgroundColor: colors[b], width: `${parts[i] * 100}%` }} />)}
    </View>
  </View>;
  return <View>
    <View style={{ flexDirection: 'row', alignItems: 'center' }}>
      <Pressable accessibilityLabel={m.status_group_label()} accessibilityRole="button" accessibilityState={{ expanded }}
        onPress={() => { haptic.selection(); setExpanded(!expanded); }}
        style={{ width: '38%', minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
        <Text style={{ flexShrink: 1, color: c.muted, fontSize: theme.base.text.xxs }}>{m.status_group_label()}</Text>
        <Icon name="Info" size={14} color={c.muted} />
      </Pressable>
      {number(m.status_server_memory(), c.muted)}{number(m.status_server_cpu(), c.muted)}
    </View>
    {compact && bands ? <View style={{ flexDirection: 'row', marginTop: -SPACE[1], marginBottom: SPACE[1] }}>
      <View style={{ width: '38%' }} />{bar(bands.mem)}{bar(bands.cpu)}
    </View> : null}
    {BANDS.map((b) => <View accessible key={b} style={{ flexDirection: 'row', alignItems: 'center', minHeight: 26 }}>
      <View style={{ width: '38%', flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
        <View style={{ width: 9, height: 9, borderRadius: RADIUS.xs, backgroundColor: colors[b] }} />
        <Text style={{ flexShrink: 1, color: c.text, fontSize: theme.base.text.xxs }}>{bandName(b)}</Text>
      </View>
      {number(bytes(pc[b].rss_bytes))}{number(pct(pc[b].cpu_pct))}
    </View>)}
    {!compact ? <View accessible style={{ flexDirection: 'row', alignItems: 'center', minHeight: 30, borderTopWidth: 1, borderTopColor: c.border }}>
      <Text style={{ width: '38%', fontSize: theme.base.text.xxs, color: c.muted }}>{m.status_usage_free_now()}</Text>
      {number(bytes(host.mem_available), c.muted)}{number(host.cpu_pct === undefined ? '—' : pct(Math.max(0, 100 - host.cpu_pct)), c.muted)}
    </View> : null}
    {expanded ? <Text style={{ ...theme.type.caption, padding: SPACE[2], backgroundColor: c.hover, color: c.muted, borderRadius: RADIUS.sm }}>
      {m.status_usage_hint()} {m.status_pc_rings()}
    </Text> : null}
  </View>;
}

export const SessionLine = memo(function SessionLine({ s, onOpen, compact }: { s: StatusSessionUse; onOpen?: (name: string) => void; compact?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const hot = compact ? (s.cpu_pct ?? 0) > 50 : isHot(s);
  const tone = hot ? theme.tokens.status.warning : c.dark ? '#5cd6cc' : '#007c85';
  const provider = providerName(s.provider as Provider);
  const kind = s.headless ? m.status_kind_headless() : m.status_kind_terminal();
  const state = stateText(s);
  const age = since(s.created_at);
  const cpu = pct(s.cpu_pct);
  const memory = bytes(s.rss_bytes);
  const label = compact ? `${s.name}, ${provider}, ${cpu}` : m.status_table_row({ name: s.name, kind: `${provider} · ${kind}`, state, cpu, memory, age });
  return <Pressable disabled={!onOpen} accessibilityRole={onOpen ? 'button' : undefined} accessibilityLabel={label}
    onPress={() => { haptic.selection(); onOpen?.(s.name); }}
    style={({ pressed }) => ({ minHeight: 44, padding: SPACE[2], gap: SPACE[1], borderTopWidth: hot ? 0 : 1, borderTopColor: c.border,
      borderRadius: hot ? RADIUS.sm : 0, backgroundColor: pressed ? c.hover : hot ? c.accentDim : 'transparent' })}>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
      <Text style={{ flex: 1, color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{s.name}</Text>
      {onOpen ? <Icon name="ChevronRight" size={14} color={c.faint} /> : null}
    </View>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
      <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1], maxWidth: '38%', minWidth: 60 }}>
        <ProviderGlyph provider={s.provider} size={14} inline />
        <Text style={{ flexShrink: 1, fontSize: theme.base.text.xxs, color: c.muted }}>{provider}</Text>
      </View>
      <View style={{ flex: 1 }}>
        <MiniSpark values={s.cpu_series} color={tone} width={120} height={23} stretch />
      </View>
      <View style={{ minWidth: 60, gap: SPACE[0.5] }}>
        <Text style={{ color: hot ? tone : c.text, textAlign: 'right', fontSize: theme.base.text.sm, fontVariant: ['tabular-nums'], fontWeight: theme.base.weight.bold }}>{cpu}</Text>
        <Track value={s.cpu_pct ?? 0} color={tone} height={3} />
      </View>
    </View>
    {!compact ? <View style={{ flexDirection: 'row', gap: SPACE[2], alignItems: 'center' }}>
      <Text style={{ flex: 1, color: c.muted, fontSize: theme.base.text.xxxs }}>{`${state} · ${kind} · ${m.status_table_open_for({ time: age })}`}</Text>
      <Text style={{ color: c.text, fontSize: theme.base.text.xxs }}>{memory}</Text>
    </View> : null}
  </Pressable>;
});

/** O brilho do mock (um disco borrado a 55 %): gradiente radial que some na borda, sem contorno. */
function Glow({ color, side }: { color: string; side: number }) {
  return <View pointerEvents="none" style={{ position: 'absolute', width: side, height: side }}>
    <Svg width={side} height={side}>
      <Defs>
        <RadialGradient id="glow" cx="50%" cy="50%" r="50%">
          <Stop offset="0" stopColor={color} stopOpacity={0.42} />
          <Stop offset="0.4" stopColor={color} stopOpacity={0.32} />
          <Stop offset="0.7" stopColor={color} stopOpacity={0.12} />
          <Stop offset="1" stopColor={color} stopOpacity={0} />
        </RadialGradient>
      </Defs>
      <Circle cx={side / 2} cy={side / 2} r={side / 2} fill="url(#glow)" />
    </Svg>
  </View>;
}

/** Medidas do desenho do ícone; o da barra (36) e o da animação da novidade (64) não são proporcionais. */
export interface GlyphDims {
  size: number; glow: number; blur: number; outer: number; inner: number; stroke: number; mark: number;
  badge: { top: number; right: number; side: number; text: 'xxxs' | 'xxs' };
}

/**
 * O desenho do ícone, sem o toque: brilho na cor do estado, memória no anel de fora e CPU no de dentro, a marca e o
 * número. Peças soltas, centradas pelo pai; `children` fica entre o brilho e os anéis (o choque do servidor fora).
 * `mark={false}` tira a marca: os anéis em miniatura do trilho de máquinas.
 */
export function HealthGlyph({ dims, glow, bands, badge, markColor, mark = true, children }: {
  dims: GlyphDims; glow: StatusGlow | null; bands: { mem: number[]; cpu: number[] } | null; badge: string | null; markColor?: string; mark?: boolean; children?: ReactNode;
}) {
  const { theme } = useUnistyles();
  const colors = useBandColors();
  const tone = useGlowColors();
  const { size } = dims;
  return <>
    {glow ? <Glow color={tone[glow]} side={dims.glow + 3 * dims.blur} /> : null}
    {children}
    <View pointerEvents="none" style={{ position: 'absolute', width: size, height: size }}>
      <Svg width={size} height={size}>
        <RingArcs cx={size / 2} r={dims.outer} width={dims.stroke} parts={bandParts(bands?.mem, colors)} />
        <RingArcs cx={size / 2} r={dims.inner} width={dims.stroke} parts={bandParts(bands?.cpu, colors)} />
      </Svg>
    </View>
    {mark ? <HangarMark size={dims.mark} color={markColor ?? theme.tokens.text.primary} /> : null}
    {badge ? <View pointerEvents="none" style={{ position: 'absolute', top: dims.badge.top, right: dims.badge.right, minWidth: dims.badge.side,
      height: dims.badge.side, borderRadius: RADIUS.full, paddingHorizontal: SPACE[1], alignItems: 'center', justifyContent: 'center',
      backgroundColor: theme.tokens.status.error }}>
      <Text style={{ color: theme.ink.onStatus, fontSize: theme.base.text[dims.badge.text], fontWeight: theme.base.weight.bold }}>{badge}</Text>
    </View> : null}
  </>;
}
