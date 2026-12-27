import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Pressable, ScrollView, Text, View, useWindowDimensions, type TextStyle } from 'react-native';
import Animated, { Easing, FadeInDown, useAnimatedProps, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withTiming, type SharedValue } from 'react-native-reanimated';
import Svg, { Circle, Defs, Line, LinearGradient, Polygon, Polyline, Stop } from 'react-native-svg';
import { useUnistyles } from 'react-native-unistyles';
import { Icon, type IconName } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { haptic } from '../../ui/haptics';
import { Sheet } from '../../ui/Sheet';
import { usePressScale } from '../../ui/pressScale';
import { useSettingsColors, withAlpha } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';

const EASE = Easing.out(Easing.cubic);
const AnimatedCircle = Animated.createAnimatedComponent(Circle);
const AnimatedPolyline = Animated.createAnimatedComponent(Polyline);
const AnimatedLine = Animated.createAnimatedComponent(Line);

// Marca do agente quando existe logo; o resto fica com o terminal.
export function sourceBrand(key: string): string | null {
  const brand = key.startsWith('anthropic:') ? 'claude' : key.startsWith('codex:') ? 'codex' : key;
  return ['claude', 'codex', 'kimi', 'antigravity', 'opencode'].includes(brand) ? brand : null;
}

export function SourceMark({ source, size = 15, color }: { source: string; size?: number; color: string }) {
  const brand = sourceBrand(source);
  return brand ? <ProviderGlyph provider={brand} size={size} inline /> : <Icon name="Terminal" size={size} color={color} />;
}

export function Segmented({ label, options, value, onChange }: { label: string; options: { key: string; label: string; disabled?: boolean }[]; value: string; onChange: (key: string) => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [frames, setFrames] = useState<Record<string, { x: number; width: number }>>({});
  const x = useSharedValue(0);
  const width = useSharedValue(0);
  const frame = frames[value];
  useEffect(() => {
    if (!frame) return;
    const config = { duration: reduced || width.value === 0 ? 0 : 240, easing: EASE };
    x.value = withTiming(frame.x, config);
    width.value = withTiming(frame.width, config);
  }, [frame?.x, frame?.width, reduced]);
  const pill = useAnimatedStyle(() => ({ width: width.value, transform: [{ translateX: x.value }] }));
  return <View accessibilityRole="tablist" accessibilityLabel={label} style={{ flexDirection: 'row', alignSelf: 'flex-start', borderRadius: RADIUS.full, backgroundColor: c.inset, borderWidth: 1, borderColor: c.border }}>
    <Animated.View style={[{ position: 'absolute', top: 4, bottom: 4, left: 0, borderRadius: RADIUS.full, backgroundColor: c.accentDim }, pill]} />
    {options.map((option) => <Pressable key={option.key} accessibilityRole="tab" accessibilityLabel={option.label} accessibilityState={{ selected: option.key === value, disabled: option.disabled }} disabled={option.disabled}
      onLayout={(event) => { const { x: left, width: size } = event.nativeEvent.layout; setFrames((all) => all[option.key]?.x === left && all[option.key]?.width === size ? all : { ...all, [option.key]: { x: left, width: size } }); }}
      onPress={() => { if (option.key !== value) { haptic.selection(); onChange(option.key); } }}
      style={{ minHeight: 44, minWidth: 44, paddingHorizontal: SPACE[3], alignItems: 'center', justifyContent: 'center', opacity: option.disabled ? 0.45 : 1 }}>
      <Text style={{ color: option.key === value ? c.text : c.muted, fontSize: theme.base.text.xs, fontWeight: option.key === value ? theme.base.weight.semibold : theme.base.weight.normal }}>{option.label}</Text>
    </Pressable>)}
  </View>;
}

export function Notice({ title, details = [] }: { title: string; details?: string[] }) {
  const { theme } = useUnistyles();
  const warning = theme.tokens.status.warning;
  return <View accessibilityRole="alert" style={{ flexDirection: 'row', gap: SPACE[2], alignItems: 'flex-start', padding: SPACE[3], borderRadius: theme.base.radius.md, backgroundColor: withAlpha(warning, 0.12) }}>
    <Icon name="TriangleAlert" size={16} color={warning} />
    <View style={{ flex: 1, gap: SPACE[1] }}>
      <Text style={{ color: warning, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{title}</Text>
      {details.map((detail) => <Text key={detail} style={{ color: warning, fontSize: theme.base.text.xxs, opacity: 0.85 }}>{detail}</Text>)}
    </View>
  </View>;
}

// O valor certo desde o primeiro quadro; cada troca entra subindo, na thread de UI.
export function RiseNumber({ text, style }: { text: string; style: TextStyle }) {
  const reduced = useReducedMotion();
  return <Animated.Text key={text} entering={reduced ? undefined : FadeInDown.duration(420)} numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.6} style={style}>{text}</Animated.Text>;
}

export function GrowFill({ percent, color, height = 5, delay = 0 }: { percent: number; color: string; height?: number; delay?: number }) {
  const reduced = useReducedMotion();
  const grow = useSharedValue(reduced ? 1 : 0);
  useEffect(() => { grow.value = reduced ? 1 : withDelay(delay, withTiming(1, { duration: 700, easing: EASE })); }, [reduced]);
  const style = useAnimatedStyle(() => ({ transform: [{ scaleX: grow.value }] }));
  return <Animated.View style={[{ height, width: `${Math.max(0, Math.min(100, percent))}%`, backgroundColor: color, borderRadius: RADIUS.xs, transformOrigin: 'left' }, style]} />;
}

// O título fica filho direto do cartão (o ícone flutua ao lado) para quem lê o cartão pelo título achar o conteúdo.
// Com `tone`, o ícone vai num quadrado tingido da cor do assunto; `accessory` (um selo) fica no canto do título.
// `beside` (um seletor) continua a frase do título, na mesma linha.
export function Panel({ title, icon, tone, accessory, beside, children }: { title: string; icon?: IconName; tone?: string; accessory?: ReactNode; beside?: ReactNode; children: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const indent = icon ? (tone ? 28 + SPACE[2] : SPACE[6]) : 0;
  return <View style={{ padding: SPACE[4], gap: SPACE[3], backgroundColor: c.inset, borderRadius: theme.base.radius.lg }}>
    {icon && (tone
      ? <View style={{ position: 'absolute', top: SPACE[4], left: SPACE[4] }}><IconChip name={icon} color={tone} /></View>
      : <View style={{ position: 'absolute', top: SPACE[4] + 3, left: SPACE[4] }}><Icon name={icon} size={16} color={c.accent} /></View>)}
    {accessory && <View style={{ position: 'absolute', top: SPACE[4] + 3, right: SPACE[4] }}>{accessory}</View>}
    {beside ? <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2], marginVertical: -SPACE[2], paddingLeft: indent }}>
      <Text accessibilityRole="header" style={{ color: c.text, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold }}>{title}</Text>{beside}
    </View>
      : <Text accessibilityRole="header" style={{ color: c.text, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, paddingLeft: indent, paddingRight: accessory ? SPACE[10] + SPACE[6] : 0, ...(tone ? { minHeight: 28, lineHeight: 28 } : {}) }}>{title}</Text>}
    {children}
  </View>;
}

/** Ícone num quadrado tingido: a cor diz o assunto (tokens, cache, limite) em todo cartão. */
export function IconChip({ name, color, size = 28 }: { name: IconName; color: string; size?: number }) {
  return <View style={{ width: size, height: size, borderRadius: RADIUS.sm, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(color, 0.16) }}><Icon name={name} size={Math.round(size * 0.55)} color={color} /></View>;
}

/** Selo de variação ou estado; o texto diz o mesmo que a cor, para quem não distingue cores. */
export function Pill({ text, color, icon }: { text: string; color: string; icon?: IconName }) {
  const { theme } = useUnistyles();
  return <View style={{ flexDirection: 'row', alignSelf: 'flex-start', alignItems: 'center', gap: SPACE[1], paddingHorizontal: SPACE[2], paddingVertical: SPACE[0.5], borderRadius: RADIUS.full, backgroundColor: withAlpha(color, 0.15) }}>
    {icon && <Icon name={icon} size={12} color={color} />}
    <Text numberOfLines={1} style={{ color, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>{text}</Text>
  </View>;
}

/** Número de relance: ícone, valor grande e o rótulo embaixo; o toque abre o detalhe exato. */
export function GlanceTile({ icon, color, label, value, valueColor, caption, exact, accessory, index }: { icon: IconName; color: string; label: string; value: string; valueColor?: string; caption?: string; exact?: ReactNode; accessory?: ReactNode; index: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const press = usePressScale();
  const [open, setOpen] = useState(false);
  // Entrada e escala do toque em views separadas: as duas animam `transform` e se atropelariam na mesma.
  return <Animated.View entering={reduced ? undefined : FadeInDown.delay(80 + index * 50).duration(360)} style={{ flexGrow: 1, flexBasis: '45%', minWidth: 140 }}><Animated.View style={press.style}>
    <Pressable accessibilityRole="button" accessibilityLabel={open ? undefined : [label, value, caption].filter(Boolean).join('. ')} accessibilityState={{ expanded: open }}
      onPressIn={press.onPressIn} onPressOut={press.onPressOut} onPress={() => { haptic.selection(); setOpen(!open); }}
      style={{ minHeight: 44, padding: SPACE[3], gap: SPACE[1], borderRadius: theme.base.radius.lg, backgroundColor: c.inset, borderWidth: 1, borderColor: open ? withAlpha(c.accent, 0.45) : 'transparent' }}>
      <View style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: SPACE[2], marginBottom: SPACE[1] }}><IconChip name={icon} color={color} />{accessory}</View>
      <Text numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.6} style={{ color: valueColor ?? c.text, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{value}</Text>
      <Text numberOfLines={1} style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{label}</Text>
      {open && !!caption && <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{caption}</Text>}
      {open && exact}
    </Pressable>
  </Animated.View></Animated.View>;
}

/** Linha de ranking: posição ou inicial tingida, nome, valor, parte do total e a barra; o primeiro fica em destaque. */
export function RankRow({ mark, color, name, value, meta, fraction, highlight = false, index = 0, onPress, onLongPress, accessibilityHint, expanded }: {
  mark: ReactNode; color: string; name: string; value: string; meta?: string; fraction: number; highlight?: boolean; index?: number;
  onPress?: () => void; onLongPress?: () => void; accessibilityHint?: string; expanded?: boolean;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Pressable accessibilityRole="button" accessibilityLabel={[name, value, meta].filter(Boolean).join('. ')} accessibilityHint={accessibilityHint} accessibilityState={expanded === undefined ? undefined : { expanded }}
    onPress={onPress && (() => { haptic.selection(); onPress(); })} onLongPress={onLongPress && (() => { haptic.light(); onLongPress(); })}
    style={{ minHeight: 44, gap: SPACE[1.5], padding: SPACE[2], borderRadius: RADIUS.md, backgroundColor: highlight ? withAlpha(color, 0.08) : 'transparent' }}>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
      <View style={{ width: 28, height: 28, borderRadius: RADIUS.sm, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(color, 0.16) }}>
        {typeof mark === 'string' ? <Text style={{ color, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.bold }}>{mark}</Text> : mark}
      </View>
      <View style={{ flex: 1, gap: SPACE[0.5] }}>
        <View style={{ flexDirection: 'row', alignItems: 'baseline', gap: SPACE[2] }}>
          <Text numberOfLines={1} style={{ flex: 1, color: c.text, fontSize: theme.base.text.sm, fontWeight: highlight ? theme.base.weight.semibold : theme.base.weight.normal }}>{name}</Text>
          <Text style={{ color: c.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>{value}</Text>
        </View>
        {!!meta && <Text numberOfLines={1} style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{meta}</Text>}
      </View>
    </View>
    <View style={{ height: 4, marginLeft: SPACE[6] + SPACE[1] + SPACE[2], borderRadius: RADIUS.xs, backgroundColor: c.hover, overflow: 'hidden' }}>
      <GrowFill percent={Math.max(0.5, fraction * 100)} color={color} height={4} delay={Math.min(index, 8) * 50} />
    </View>
  </Pressable>;
}

/** Folha que monta ao abrir e só desmonta depois de sair: tirada da árvore ainda aberta, no iOS sobra uma foto parada dela na tela. */
export function ReportSheet({ open, onDismiss, children, sizes = ['auto'], scrollable }: { open: boolean; onDismiss: () => void; children: ReactNode; sizes?: ('auto' | 'large')[]; scrollable?: boolean }) {
  const [mounted, setMounted] = useState(open);
  // O dado some no instante em que fecham; a folha desce mostrando o último conteúdo.
  const shown = useRef(children);
  if (children) shown.current = children;
  if (open && !mounted) setMounted(true);
  if (!mounted) return null;
  const gone = () => { setMounted(false); onDismiss(); };
  return <Sheet open={open} onDismiss={gone} onPresentError={gone} sizes={sizes} scrollable={scrollable}>{shown.current}</Sheet>;
}

/** Rolagem de folha que se ajusta ao conteúdo: cresce até parte da tela e só então rola. */
export function SheetScroll({ children, label }: { children: ReactNode; label?: string }) {
  const { height } = useWindowDimensions();
  return <ScrollView accessibilityRole={label ? 'radiogroup' : undefined} accessibilityLabel={label} nestedScrollEnabled keyboardShouldPersistTaps="handled" style={{ maxHeight: Math.round(height * 0.6) }}>{children}</ScrollView>;
}

export function SheetTitle({ children }: { children: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Text accessibilityRole="header" style={{ color: c.text, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold }}>{children}</Text>;
}

/** Escolha única numa folha baixa: o botão mostra a escolhida, a folha lista as opções e fecha ao escolher. */
export function Picker({ label, value, options, onChange, title, compact = false }: { label: string; value: string; options: { key: string; label: string; detail?: string }[]; onChange: (key: string) => void; title?: string; compact?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [open, setOpen] = useState(false);
  const current = options.find((option) => option.key === value)?.label ?? value;
  return <>
    <Pressable accessibilityRole="button" accessibilityLabel={`${label}: ${current}`} onPress={() => { haptic.selection(); setOpen(true); }}
      style={{ minHeight: 44, flexShrink: 1, justifyContent: 'center', alignSelf: 'flex-start' }}>
      <View style={{ minHeight: compact ? 30 : 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[1], paddingHorizontal: compact ? SPACE[2] : SPACE[3], borderRadius: RADIUS.full, borderWidth: 1, borderColor: withAlpha(c.accent, 0.5), backgroundColor: c.accentDim }}>
        <Text numberOfLines={1} style={{ flexShrink: 1, color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{current}</Text>
        <Icon name="ChevronDown" size={14} color={c.muted} />
      </View>
    </Pressable>
    <ReportSheet open={open} onDismiss={() => setOpen(false)}>
      <View style={{ paddingHorizontal: SPACE[4], paddingBottom: SPACE[5], gap: SPACE[2] }}>
        <SheetTitle>{title ?? label}</SheetTitle>
        <SheetScroll label={title ?? label}>
          {options.map((option) => {
            const selected = option.key === value;
            const color = selected ? c.accentText : c.text;
            return <Pressable key={option.key} accessibilityRole="radio" accessibilityLabel={[option.label, option.detail].filter(Boolean).join(', ')} accessibilityState={{ checked: selected }}
              onPress={() => { setOpen(false); if (!selected) { haptic.selection(); onChange(option.key); } }}
              style={({ pressed }) => ({ minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: SPACE[3], borderTopWidth: 1, borderColor: c.border, backgroundColor: pressed ? c.hover : 'transparent' })}>
              <Text style={{ flex: 1, color, fontSize: theme.base.text.sm, fontWeight: selected ? theme.base.weight.semibold : theme.base.weight.normal }}>{option.label}</Text>
              {!!option.detail && <Text numberOfLines={1} style={{ flexShrink: 1, color: selected ? color : c.muted, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] }}>{option.detail}</Text>}
              {selected && <Icon name="Check" size={18} color={c.accentText} />}
            </Pressable>;
          })}
        </SheetScroll>
      </View>
    </ReportSheet>
  </>;
}

export function Ring({ fraction, color, value, label, size = 92 }: { fraction: number; color: string; value: string; label: string; size?: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const radius = 40;
  const length = 2 * Math.PI * radius;
  const target = Math.max(0, Math.min(1, fraction));
  const fill = useSharedValue(reduced ? target : 0);
  useEffect(() => { fill.value = reduced ? target : withTiming(target, { duration: 1100, easing: EASE }); }, [target, reduced]);
  const props = useAnimatedProps(() => ({ strokeDashoffset: length * (1 - fill.value) }));
  return <View accessible accessibilityRole="image" accessibilityLabel={`${label}: ${value}`} style={{ width: size, height: size }}>
    <Svg width={size} height={size} viewBox="0 0 100 100">
      <Circle cx={50} cy={50} r={radius} stroke={c.hover} strokeWidth={10} fill="none" />
      <AnimatedCircle cx={50} cy={50} r={radius} stroke={color} strokeWidth={10} fill="none" strokeLinecap="round" strokeDasharray={`${length} ${length}`} animatedProps={props} transform="rotate(-90 50 50)" />
    </Svg>
    {/* Pequeno, só o número cabe no meio: o rótulo fica na leitura de tela. */}
    {size >= 60 ? <View style={{ position: 'absolute', top: 0, left: 0, right: 0, bottom: 0, alignItems: 'center', justifyContent: 'center' }}>
      <Text style={{ color: c.text, fontSize: theme.base.text.base, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{value}</Text>
      {!!label && <Text style={{ color: c.muted, fontSize: theme.base.text.xxxs }}>{label}</Text>}
    </View> : size >= 40 && <View style={{ position: 'absolute', top: 0, left: 0, right: 0, bottom: 0, alignItems: 'center', justifyContent: 'center' }}>
      <Text numberOfLines={1} adjustsFontSizeToFit style={{ color: c.text, fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{value}</Text>
    </View>}
  </View>;
}

/** Rosca: cada parte um arco que se desenha ao aparecer, com o total no meio. */
export function Donut({ parts, center, label, size = 132 }: { parts: { key: string; value: number; color: string }[]; center: ReactNode; label: string; size?: number }) {
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const total = parts.reduce((sum, part) => sum + Math.max(0, part.value), 0);
  const grow = useSharedValue(reduced ? 1 : 0);
  useEffect(() => { grow.value = reduced ? 1 : withTiming(1, { duration: 900, easing: EASE }); }, [reduced, total]);
  let offset = 0;
  return <View accessible accessibilityRole="image" accessibilityLabel={label} style={{ width: size, height: size }}>
    <Svg width={size} height={size} viewBox="0 0 100 100">
      <Circle cx={50} cy={50} r={DONUT_R} stroke={c.hover} strokeWidth={12} fill="none" />
      {total > 0 && parts.map((part) => {
        const share = Math.max(0, part.value) / total;
        const start = offset;
        offset += share;
        return <DonutArc key={part.key} start={start} share={share} color={part.color} grow={grow} />;
      })}
    </Svg>
    <View style={{ position: 'absolute', top: 0, left: 0, right: 0, bottom: 0, alignItems: 'center', justifyContent: 'center', padding: SPACE[5] }}>{center}</View>
  </View>;
}

const DONUT_R = 40;
const DONUT_LENGTH = 2 * Math.PI * DONUT_R;

function DonutArc({ start, share, color, grow }: { start: number; share: number; color: string; grow: SharedValue<number> }) {
  // Um respiro entre as partes; parte pequena demais fica sem ele para não sumir.
  const arc = Math.max(0, DONUT_LENGTH * share - (share > 0.02 ? 1.2 : 0));
  const props = useAnimatedProps(() => ({ strokeDashoffset: arc * (1 - grow.value) }));
  return <AnimatedCircle cx={50} cy={50} r={DONUT_R} stroke={color} strokeWidth={12} fill="none" strokeDasharray={`${arc} ${DONUT_LENGTH}`} animatedProps={props} transform={`rotate(${-90 + start * 360} 50 50)`} />;
}

// Gasto acumulado do mês: linha que se desenha, projeção tracejada até o último dia e o mês passado pontilhado.
export function ForecastLine({ cumulative, daysInMonth, projected, lastMonth, label }: { cumulative: number[]; daysInMonth: number; projected: number; lastMonth: number | null; label: string }) {
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const [width, setWidth] = useState(280);
  const height = 96;
  const top = Math.max(projected, lastMonth ?? 0, cumulative.at(-1) ?? 0, 1) * 1.05;
  const x = (index: number) => index / Math.max(1, daysInMonth - 1) * width;
  const y = (value: number) => height - 4 - value / top * (height - 8);
  const points = cumulative.map((value, index) => ({ x: x(index), y: y(value) }));
  const length = points.reduce((sum, point, index) => index ? sum + Math.hypot(point.x - points[index - 1].x, point.y - points[index - 1].y) : 0, 0) || 1;
  const end = points.at(-1) ?? { x: 0, y: height };
  const draw = useSharedValue(reduced ? 1 : 0);
  useEffect(() => { draw.value = reduced ? 1 : withTiming(1, { duration: 1100, easing: EASE }); }, [reduced, width, cumulative.length]);
  const lineProps = useAnimatedProps(() => ({ strokeDashoffset: length * (1 - draw.value) }));
  const projectionProps = useAnimatedProps(() => ({ opacity: Math.max(0, (draw.value - 0.8) * 5) }));
  return <View accessible accessibilityRole="image" accessibilityLabel={label} onLayout={(event) => setWidth(Math.max(1, event.nativeEvent.layout.width))} style={{ height }}>
    <Svg width={width} height={height}>
      <Defs><LinearGradient id="forecastArea" x1="0" x2="0" y1="0" y2="1"><Stop offset="0" stopColor={c.accent} stopOpacity={0.3} /><Stop offset="1" stopColor={c.accent} stopOpacity={0} /></LinearGradient></Defs>
      {lastMonth !== null && <Line x1={0} x2={width} y1={y(lastMonth)} y2={y(lastMonth)} stroke={c.muted} strokeDasharray="2 4" strokeOpacity={0.7} />}
      {points.length > 1 && <Polygon points={`0,${height} ${points.map((p) => `${p.x},${p.y}`).join(' ')} ${end.x},${height}`} fill="url(#forecastArea)" />}
      <AnimatedPolyline points={points.map((p) => `${p.x},${p.y}`).join(' ')} fill="none" stroke={c.accent} strokeWidth={2.2} strokeDasharray={`${length} ${length}`} animatedProps={lineProps} />
      <AnimatedLine x1={end.x} y1={end.y} x2={width - 4} y2={y(projected)} stroke={c.accent} strokeWidth={2} strokeDasharray="4 4" animatedProps={projectionProps} />
      <AnimatedCircle cx={width - 4} cy={y(projected)} r={3.5} fill={c.accent} animatedProps={projectionProps} />
    </Svg>
  </View>;
}

/** Quantas contas ou itens cabem lado a lado na comparação. */
export const COMPARE_MAX = 4;

/** Sigla do selo: a inicial das duas primeiras palavras do nome. */
export const initials = (label: string) => label.split(/[\s/_·-]+/).filter(Boolean).slice(0, 2).map((word) => word[0]!.toLocaleUpperCase()).join('') || '?';
