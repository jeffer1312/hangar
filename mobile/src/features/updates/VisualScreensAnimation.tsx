import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { visualPercent } from '@hangar/core';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { SwipeCompare, useSwipeDivider } from '../workReview/CompareCurtain';
import { VISUAL_CARD_THUMB, VisualCardFrame, VisualPairRow, VisualThumb, visualCardTitle } from '../visual/VisualCard';
import { VisualDiffStat, VisualModePicker, VisualOnion, VisualSideBySide, VisualSizes, type VisualMode } from '../visual/VisualCompareSheet';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// O cartão do fim do turno abre a comparação, que passa pelos quatro modos.
const OPEN = 2.4;
const MODE_AT = [OPEN, 3.6, 5.6, 7.2];
const MODES: VisualMode[] = ['side', 'swipe', 'onion', 'diff'];
const CYCLE = 9.4;
// Parada, mostra o Arrastar com a divisória no meio: é o quadro que explica a comparação.
const STILL = 4;
// A divisória anda e o depois aparece na thread de UI, depois de um respiro no modo.
const SPLIT = { from: 0.82, to: 0.22 };
const MOVE_DELAY = 200;
const SWIPE_MS = 1600;
const FADE_MS = 1200;
const RATIO = 800 / 1280;
const SIZE = { width: 1280, height: 800, before_bytes: 39_000, after_bytes: 45_000 };
const CHANGED = { orders: 0.18, form: 0.007 };
const noop = () => {};
const source = (uri: string) => ({ uri, headers: {} });

// A página de exemplo: esquerda, topo, largura e altura em fração, e a cor; a mesma do desktop.
type Block = [number, number, number, number, string];
const PAGE = '#f4f3ef';
const WHITE = '#ffffff';
const INK = '#2b2b2b';
const MUTED = '#9a9a9a';
const LINE = '#e3e0d8';
const GREY = '#d9d6cf';
const GREEN = '#1f9d55';
const MARK = '#ff2d95';
const REGIONS: [number, number, number, number][] = [[0.81, 0.1, 0.17, 0.08], [0.19, 0.18, 0.79, 0.65]];

function shell(): Block[] {
  return [[0, 0, 1, 0.09, WHITE], [0.02, 0.03, 0.12, 0.03, INK], [0, 0.09, 0.17, 0.91, WHITE],
    ...[0, 1, 2, 3].map((i): Block => [0.025, 0.15 + i * 0.05, 0.08, 0.018, MUTED])];
}

/** /pedidos: depois, botão verde, resumos com mais respiro e a fileira de filtros acima da tabela. */
function orders(after: boolean): Block[] {
  const page = shell();
  page.push([0.2, 0.13, 0.12, 0.04, INK], [0.33, 0.145, 0.05, 0.015, GREEN],
    after ? [0.82, 0.11, 0.15, 0.06, GREEN] : [0.86, 0.12, 0.11, 0.05, GREY]);
  const [top, tall, inset] = after ? [0.19, 0.15, 0.03] : [0.21, 0.12, 0.02];
  for (const x of [0.2, 0.47, 0.74]) {
    page.push([x, top, 0.23, tall, WHITE], [x + 0.015, top + inset, 0.06, 0.015, MUTED], [x + 0.015, top + inset + 0.04, 0.03, 0.03, INK]);
  }
  if (after) for (let i = 0; i < 4; i++) page.push([0.2 + i * 0.075, 0.38, 0.065, 0.035, LINE]);
  const table = after ? 0.45 : 0.37;
  page.push([0.2, table, 0.77, 0.36, WHITE]);
  for (let row = 0; row < 5; row++) {
    const y = table + 0.03 + row * 0.065;
    if (row > 0) page.push([0.2, y - 0.02, 0.77, 0.003, LINE]);
    [0.22, 0.38, 0.56, 0.75].forEach((x, k) => page.push([x, y, k === 0 ? 0.05 : 0.08, 0.018, row === 0 ? MUTED : INK]));
  }
  return page;
}

/** /pedidos/novo: só o botão de salvar muda de cor. */
function newOrder(after: boolean): Block[] {
  const page = shell();
  page.push([0.2, 0.13, 0.18, 0.04, INK]);
  for (let i = 0; i < 3; i++) page.push([0.2, 0.22 + i * 0.11, 0.1, 0.018, MUTED], [0.2, 0.25 + i * 0.11, 0.42, 0.05, WHITE]);
  page.push([0.2, 0.58, 0.12, 0.055, after ? GREEN : GREY]);
  return page;
}

const pct = (v: number) => `${v * 100}%` as const;
const light = (hex: string) => (parseInt(hex.slice(1, 3), 16) + parseInt(hex.slice(3, 5), 16) + parseInt(hex.slice(5, 7), 16)) / 765;
// O que não mudou fica cinza e apagado, como na imagem da diferença do servidor.
const dim = (hex: string) => { const g = Math.round((0.24 + light(hex) * 0.4) * 255).toString(16).padStart(2, '0'); return `#${g}${g}${g}`; };

function Page({ blocks, background = PAGE }: { blocks: Block[]; background?: string }) {
  return (
    <View style={[styles.page, { backgroundColor: background }]}>
      {blocks.map(([x, y, w, h, color], i) => (
        <View key={i} style={[styles.block, { left: pct(x), top: pct(y), width: pct(w), height: pct(h), backgroundColor: color }]} />
      ))}
    </View>
  );
}

const ORDERS = { before: orders(false), after: orders(true) };
const FORM = { before: newOrder(false), after: newOrder(true) };
const DIFF = (() => {
  const key = (b: Block) => b.join(',');
  const before = new Set(ORDERS.before.map(key));
  const after = new Set(ORDERS.after.map(key));
  const kept = ORDERS.before.filter((b) => after.has(key(b))).map(([x, y, w, h, c]): Block => [x, y, w, h, dim(c)]);
  const changed = [...ORDERS.before.filter((b) => !after.has(key(b))), ...ORDERS.after.filter((b) => !before.has(key(b)))];
  return { kept, changed };
})();

/** A diferença: o que ficou igual apagado, o que mudou na cor de marca e uma caixa em volta de cada região. */
function Difference() {
  return (
    <View style={styles.page}>
      <Page blocks={DIFF.kept} background={dim(PAGE)} />
      {DIFF.changed.map(([x, y, w, h, color], i) => (
        <View key={i} style={[styles.block, { left: pct(x), top: pct(y), width: pct(w), height: pct(h) },
          light(color) < 0.6 ? styles.markFill : styles.markLine]} />
      ))}
      {REGIONS.map(([x, y, w, h], i) => (
        <View key={`r${i}`} style={[styles.block, styles.region, { left: pct(x), top: pct(y), width: pct(w), height: pct(h) }]} />
      ))}
    </View>
  );
}

const drawOrders = (side: 'before' | 'after') => <Page blocks={ORDERS[side]} />;

function Card() {
  const thumb = (blocks: Block[], uri: string) => (
    <VisualThumb source={source(uri)} width={VISUAL_CARD_THUMB} ratio={RATIO} drawing={<Page blocks={blocks} />} />
  );
  const row = (blocks: { before: Block[]; after: Block[] }, path: string, changed: number, id: string) => {
    const share = visualPercent(changed);
    return <VisualPairRow before={thumb(blocks.before, `${id}-before`)} after={thumb(blocks.after, `${id}-after`)} path={path}
      changed={m.visual_changed({ pct: share })} pct={share} onPress={noop} />;
  };
  return (
    <VisualCardFrame title={visualCardTitle(2)} onOpen={noop}>
      {row(ORDERS, '/pedidos', CHANGED.orders, 'orders')}
      {row(FORM, '/pedidos/novo', CHANGED.form, 'form')}
    </VisualCardFrame>
  );
}

export function VisualScreensAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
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
  const t = useScriptStep(MODE_AT, CYCLE, STILL, still);
  const mode = t < OPEN ? null : MODES[MODE_AT.filter((at) => t >= at).length - 1]!;

  const divider = useSwipeDivider();
  const { pos } = divider;
  const fade = useSharedValue(0);
  useEffect(() => {
    if (mode !== 'swipe') return;
    if (still) { pos.value = 0.5; return; }
    pos.value = SPLIT.from;
    pos.value = withDelay(MOVE_DELAY, withTiming(SPLIT.to, { duration: SWIPE_MS }));
  }, [mode, still, pos]);
  useEffect(() => {
    if (mode !== 'onion') return;
    fade.value = 0;
    fade.value = withDelay(MOVE_DELAY, withTiming(1, { duration: FADE_MS }));
  }, [mode, fade]);
  const over = useAnimatedStyle(() => ({ opacity: fade.value }));

  const gap = theme.base.space[2];
  const inner = width - theme.base.space[3] * 2 - 2;
  const height = inner * RATIO;
  const half = (inner - gap) / 2;
  // Seletor, palco e rodapé: o cartão da conversa ocupa a mesma altura, e a troca de cena não mexe no tamanho.
  const minHeight = height + 96;
  let content = null;
  if (mode === 'side') {
    content = <VisualSideBySide gap={gap}
      before={<View style={{ width: half, height: half * RATIO }}><Page blocks={ORDERS.before} /></View>}
      after={<View style={{ width: half, height: half * RATIO }}><Page blocks={ORDERS.after} /></View>} />;
  } else if (mode === 'swipe') {
    content = <SwipeCompare before={source('before')} after={source('after')} width={inner} height={height} leftTag={m.work_review_before()}
      rightTag={m.work_review_after()} divider={divider} drawing={drawOrders} />;
  } else if (mode === 'onion') {
    content = <VisualOnion width={inner} height={height} overStyle={over} rightTag={m.work_review_after()}
      before={<Page blocks={ORDERS.before} />} after={<Page blocks={ORDERS.after} />} />;
  } else if (mode === 'diff') {
    content = <View style={{ width: inner, height }}><Difference /></View>;
  }
  const enter = still ? undefined : FadeIn.duration(240);
  return (
    <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
      {mode === null ? (
        <Animated.View key="card" entering={enter} style={[styles.scene, { minHeight }]}><Card /></Animated.View>
      ) : (
        <Animated.View key="compare" entering={enter} style={[styles.scene, { minHeight }]}>
          <VisualModePicker mode={mode} onPick={noop} />
          <View style={[styles.stageBox, { height }]}>{content}</View>
          {mode === 'diff' ? <VisualDiffStat pct={visualPercent(CHANGED.orders)} regions={REGIONS.length} masks={0} /> : <VisualSizes pair={SIZE} />}
        </Animated.View>
      )}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: { padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  scene: { justifyContent: 'center', gap: theme.base.space[2] },
  stageBox: { alignItems: 'center', justifyContent: 'center', overflow: 'hidden', borderRadius: theme.base.radius.sm,
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.bg.base },
  page: { ...StyleSheet.absoluteFillObject, overflow: 'hidden' },
  block: { position: 'absolute' },
  markFill: { backgroundColor: MARK },
  markLine: { borderWidth: 1, borderColor: MARK, backgroundColor: 'rgba(255, 45, 149, 0.12)' },
  region: { borderWidth: 1.5, borderColor: MARK },
}));
