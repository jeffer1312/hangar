import { useEffect, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { Easing, useAnimatedProps, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withTiming } from 'react-native-reanimated';
import Svg, { Circle, Defs, Line, LinearGradient, Polygon, Polyline, Stop } from 'react-native-svg';
import { useUnistyles } from 'react-native-unistyles';
import { DAY, summedWeek, weekSeries, type CostsWeekAccount, type WeekPoint } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { number } from './ReportUI';
import { dayAndHour, weekday } from './WeekLimit';

const EASE = Easing.out(Easing.cubic);
const AnimatedPolyline = Animated.createAnimatedComponent(Polyline);
const HEIGHT = 140;
const AXIS = 36;
const LABEL = 40;
const RESET_LABEL = 100;

/** A % ao longo da semana: a atual até agora, cheia, e a comparada inteira, tracejada. */
export function WeekLines({ account: raw, now, other, history, label }: { account: CostsWeekAccount; now: number; other: WeekPoint; history: [number, number][]; label: string }) {
  const account = summedWeek(raw);
  const resets = (raw.resets ?? []).map(([ts]) => ts);
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [width, setWidth] = useState(270);
  const length = Math.max(1, account.reset_ts - account.inicio_ts);
  const x = (ts: number, start: number) => Math.max(0, Math.min(1, (ts - start) / length)) * width;
  const series = weekSeries(account, now).points;
  // Com reset dado a semana passa de 100%, e a escala sobe junto; a média não tem curva, só o ponto.
  const top = Math.max(100, other.pct ?? 0, ...series.map(([, pct]) => pct), ...history.map(([, pct]) => pct));
  const y = (pct: number) => HEIGHT - Math.max(0, pct) / top * HEIGHT;
  const mine = series.map(([ts, pct]) => ({ x: x(ts, account.inicio_ts), y: y(pct) }));
  const theirs = history.length ? [{ x: 0, y: y(0) }, ...history.map(([ts, pct]) => ({ x: x(ts, other.start), y: y(pct) }))] : [];
  const end = mine[mine.length - 1];
  const path = (points: { x: number; y: number }[]) => points.map((point) => `${point.x},${point.y}`).join(' ');
  const stroke = mine.reduce((sum, point, index) => index ? sum + Math.hypot(point.x - mine[index - 1].x, point.y - mine[index - 1].y) : 0, 0) || 1;
  const draw = useSharedValue(reduced ? 1 : 0);
  useEffect(() => { draw.value = reduced ? 1 : withTiming(1, { duration: 900, easing: EASE }); }, [reduced]);
  const line = useAnimatedProps(() => ({ strokeDashoffset: stroke * (1 - draw.value) }));
  const otherY = other.pct === null ? null : y(other.pct);
  const mineOnTop = otherY === null || end.y <= otherY;
  // Rótulo à direita do ponto; perto da borda ele passa para a esquerda.
  const side = end.x + SPACE[2] + LABEL <= width ? { left: end.x + SPACE[2] } : { left: Math.max(0, end.x - SPACE[2] - LABEL), textAlign: 'right' as const };
  const value = (pct: number, top: number, above: boolean, color: string) => <Text style={{ position: 'absolute', width: LABEL, top: Math.max(0, Math.min(HEIGHT - 16, above ? top - 17 : top + 2)), color, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'], ...side }}>{`${number(pct)}%`}</Text>;
  const last = resets.at(-1);
  const resetText = last === undefined ? null : m.custos_reset_em({ quando: dayAndHour(last) });
  const resetX = last === undefined ? 0 : x(last, account.inicio_ts);
  // O rótulo do reset fica à esquerda da linha, longe do "agora"; no começo da semana só cabe à direita.
  const resetRight = resetX < RESET_LABEL;
  const nowLeft = Math.max(0, Math.min(width - LABEL, end.x - LABEL / 2));
  const nowHidden = resetText !== null && (resetRight ? nowLeft < resetX + RESET_LABEL : resetX + SPACE[1] > width - LABEL);
  return <View style={{ gap: SPACE[1] }}>
    <View>
      <Text style={{ marginLeft: AXIS + (resetText ? Math.min(width - LABEL, Math.max(nowLeft, resetX + SPACE[1])) : nowLeft), width: LABEL, textAlign: 'center', color: c.muted, fontSize: theme.base.text.xxxs, opacity: nowHidden ? 0 : 1 }}>{m.custos_semana_agora()}</Text>
      {resetText && <View style={{ position: 'absolute', bottom: 0, flexDirection: 'row', alignItems: 'center', gap: SPACE[1], ...(resetRight ? { left: AXIS + resetX } : { right: width - resetX }) }}>
        <Icon name="RotateCcw" size={10} color={c.text} />
        <Text numberOfLines={1} style={{ color: c.text, fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold }}>{resetText}</Text>
      </View>}
    </View>
    <View accessible accessibilityRole="image" accessibilityLabel={[`${m.custos_semana_esta()}: ${number(account.pct)}%`, `${label}: ${other.pct === null ? m.custos_semana_sem_pct() : `${number(other.pct)}%`}`, resetText].filter(Boolean).join('. ')} style={{ flexDirection: 'row' }}>
      <View style={{ width: AXIS, height: HEIGHT }}>{[100, 50, 0].map((pct) => <Text key={pct} style={{ position: 'absolute', top: Math.min(HEIGHT - 14, Math.max(0, y(pct) - 7)), color: c.muted, fontSize: theme.base.text.xxxs }}>{`${pct}%`}</Text>)}</View>
      <View onLayout={(event) => setWidth(Math.max(1, event.nativeEvent.layout.width))} style={{ flex: 1, height: HEIGHT }}>
        <Svg width={width} height={HEIGHT}>
          <Defs><LinearGradient id="weekCompareArea" x1="0" x2="0" y1="0" y2="1"><Stop offset="0" stopColor={c.accent} stopOpacity={0.3} /><Stop offset="1" stopColor={c.accent} stopOpacity={0} /></LinearGradient></Defs>
          {[100, 50, 0].map((pct) => <Line key={pct} x1={0} x2={width} y1={y(pct)} y2={y(pct)} stroke={c.border} />)}
          <Line x1={end.x} x2={end.x} y1={0} y2={HEIGHT} stroke={c.borderStrong} />
          {theirs.length > 1 && <Polyline points={path(theirs)} fill="none" stroke={c.muted} strokeWidth={1.8} strokeDasharray="4 4" />}
          <Polygon points={`0,${HEIGHT} ${path(mine)} ${end.x},${HEIGHT}`} fill="url(#weekCompareArea)" />
          <AnimatedPolyline points={path(mine)} fill="none" stroke={c.accent} strokeWidth={2.6} strokeLinejoin="round" strokeDasharray={`${stroke} ${stroke}`} animatedProps={line} />
          {resets.map((ts) => <Line key={ts} x1={x(ts, account.inicio_ts)} x2={x(ts, account.inicio_ts)} y1={0} y2={HEIGHT} stroke={c.text} strokeOpacity={0.75} />)}
          {otherY !== null && <Circle cx={end.x} cy={otherY} r={4} fill={c.muted} />}
          <Circle cx={end.x} cy={end.y} r={5} fill={c.accent} />
        </Svg>
        {value(account.pct, end.y, mineOnTop, c.accentText)}
        {otherY !== null && value(other.pct!, otherY, !mineOnTop, c.muted)}
      </View>
    </View>
    <View style={{ flexDirection: 'row', marginLeft: AXIS }}>{Array.from({ length: 7 }, (_, index) => <Text key={index} numberOfLines={1} style={{ flex: 1, color: c.muted, fontSize: theme.base.text.xxxs }}>{weekday(account.inicio_ts + index * DAY)}</Text>)}</View>
  </View>;
}

export interface WeekBar { key: string; label: string; name: string; value: number; text: string; current?: boolean; picked?: boolean; onPick?: () => void }

const BAR = 116;

/** Uma barra por semana até o mesmo ponto; tocar numa anterior passa a comparação para ela. */
export function WeekBars({ bars, mean }: { bars: WeekBar[]; mean: { value: number; text: string } | null }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const top = Math.max(1e-9, ...bars.map((bar) => bar.value));
  const warning = theme.tokens.status.warning;
  return <View style={{ gap: SPACE[2] }}>
    <View>
      <View style={{ flexDirection: 'row', alignItems: 'flex-end', gap: SPACE[2] }}>{bars.map((bar, index) => {
        const color = bar.current ? c.accent : bar.picked ? c.muted : c.borderStrong;
        const strong = bar.current || bar.picked;
        const spoken = `${bar.name}: ${bar.text}`;
        const column = { flex: 1, height: BAR + 40, justifyContent: 'flex-end', alignItems: 'center', gap: SPACE[1] } as const;
        const content = <>
          <Text numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.75} style={{ marginBottom: 'auto', color: strong ? c.text : c.muted, fontSize: theme.base.text.xxs, fontWeight: strong ? theme.base.weight.bold : theme.base.weight.normal, fontVariant: ['tabular-nums'] }}>{bar.text}</Text>
          <Rise height={Math.max(3, bar.value / top * BAR)} color={color} delay={index * 50} />
          <Text numberOfLines={1} style={{ height: 15, color: bar.current ? c.accentText : bar.picked ? c.text : c.muted, fontSize: theme.base.text.xxxs, fontWeight: strong ? theme.base.weight.semibold : theme.base.weight.normal }}>{bar.label}</Text>
        </>;
        const { onPick } = bar;
        return onPick ? <Pressable key={bar.key} accessibilityRole="button" accessibilityLabel={spoken} accessibilityState={{ selected: !!bar.picked }}
          onPress={() => { haptic.selection(); onPick(); }} style={column}>{content}</Pressable>
          : <View key={bar.key} accessible accessibilityLabel={spoken} style={column}>{content}</View>;
      })}</View>
      {mean && <View pointerEvents="none" style={{ position: 'absolute', left: 0, right: 0, bottom: 15 + SPACE[1] + mean.value / top * BAR }}><Svg width="100%" height={2}><Line x1="0" x2="100%" y1={1} y2={1} stroke={warning} strokeWidth={1.4} strokeDasharray="4 4" /></Svg></View>}
    </View>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'space-between', columnGap: SPACE[3], rowGap: SPACE[1] }}>
      <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{m.mobile_costs_bars_hint()}</Text>
      {mean && <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
        <Svg width={14} height={2}><Line x1={0} x2={14} y1={1} y2={1} stroke={warning} strokeWidth={1.4} strokeDasharray="4 4" /></Svg>
        <Text style={{ color: c.muted, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{m.mobile_costs_bar_mean({ valor: mean.text })}</Text>
      </View>}
    </View>
  </View>;
}

function Rise({ height, color, delay }: { height: number; color: string; delay: number }) {
  const reduced = useReducedMotion();
  const grow = useSharedValue(reduced ? 1 : 0);
  useEffect(() => { grow.value = reduced ? 1 : withDelay(delay, withTiming(1, { duration: 500, easing: EASE })); }, [reduced]);
  const style = useAnimatedStyle(() => ({ transform: [{ scaleY: grow.value }] }));
  return <Animated.View style={[{ width: '82%', maxWidth: 56, height, borderTopLeftRadius: RADIUS.sm, borderTopRightRadius: RADIUS.sm, backgroundColor: color, transformOrigin: 'bottom' }, style]} />;
}
