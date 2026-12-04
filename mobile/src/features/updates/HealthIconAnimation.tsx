import { useEffect, useMemo, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import Svg from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { healthOf, type StatusAttention, type StatusPart, type StatusSnapshot } from '@hangar/core';
import { HangarMark } from '../../ui/HangarMark';
import { withAlpha } from '../config/colors';
import { INK, RADIUS, SPACE } from '../../theme/scale';
import { HangarPartsCard, HealthCard } from '../status/StatusBlocks';
import { RingArcs, useBandColors } from '../status/StatusParts';
import { BANDS, bandsOf } from '../status/format';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';

// Roteiro do `saude-do-hangar`: a marca do Hangar com os dois anéis, a memória do PC subindo até o aviso amarelo (85 %) e o
// problema sério (93 %), que acende o número; embaixo, o topo da tela Status e o bloco "O Hangar em si".
const CYCLE = 7;
/** Memória usada do PC (%) a partir de cada degrau. */
export const STEPS: readonly (readonly [number, number])[] = [[0, 58], [2, 76], [3, 89], [4, 95]];
const AT = STEPS.map(([at]) => at).slice(1);
// Movimento reduzido e fora da tela: o quadro com o problema sério aceso.
const STILL = 5;
const SIZE = 64;
const GIB = 1024 ** 3;
const MIB = 1024 ** 2;
const TOTAL = 32 * GIB;
const HANGAR = 1.4 * GIB;
const AGENTS = 6.2 * GIB;
const noop = () => {};

export const memoryAt = (t: number): number => [...STEPS].reverse().find(([at]) => t >= at)?.[1] ?? STEPS[0][1];

/** Vinte pontos de CPU (% de um núcleo) com uma onda leve. */
const wave = (base: number, phase: number) => Array.from({ length: 20 }, (_, i) => Math.max(0, base + base * 0.4 * Math.sin((i + phase) / 2.6)));
const part = (key: string, count: number, rss: number, cpu: number, phase: number): StatusPart =>
  ({ key, count, rss_bytes: rss, cpu_pct: cpu, cpu_series: wave(cpu, phase) });

/** Retrato de amostra com a memória do PC em `memory`; o aviso segue os limiares do servidor (85 % e 93 %). */
export function sample(memory: number): StatusSnapshot {
  const used = TOTAL * memory / 100;
  const rest = used - HANGAR - AGENTS;
  const top = Math.round(rest * 0.6);
  const attention: StatusAttention[] = memory >= 85
    ? [{ severity: memory >= 93 ? 'bad' : 'warn', code: 'host_memory_full', target: 'host', args: [String(memory), 'chrome', String(top)] }] : [];
  return {
    generated_at: new Date(0).toISOString(),
    host: { mem_total: TOTAL, mem_available: TOTAL - used, swap_total: 0, swap_used: 0, cpus: 16, cpu_pct: 18 + (memory - 58) * 0.3,
      disk_home: { used: 300 * GIB, total: 1000 * GIB }, dir_hangar: { computing: false }, dir_build_cache: { computing: false } },
    pc: {
      hangar: { rss_bytes: HANGAR, cpu_pct: 1.6 },
      agents: { rss_bytes: AGENTS, cpu_pct: 7.4 },
      rest: { rss_bytes: rest, cpu_pct: 9 + (memory - 58) * 0.3 },
      hangar_parts: [part('server', 1, 182 * MIB, 2.1, 0), part('app', 1, 410 * MIB, 6.5, 3), part('cano', 4, 96 * MIB, 0.8, 6),
        part('tmux', 1, 24 * MIB, 0.3, 9), part('helpers', 6, 720 * MIB, 9.2, 12)],
      rest_top: [{ name: 'chrome', rss_bytes: top }],
      cpu_history: [],
    },
    attention,
  };
}

/** A marca do Hangar no tamanho da animação, com os mesmos anéis, brilho e número do `HealthIcon`, sem o toque. */
function Glyph({ snap }: { snap: StatusSnapshot }) {
  const { theme } = useUnistyles();
  const colors = useBandColors();
  const health = healthOf(snap);
  const bands = bandsOf(snap);
  const glow = health.glow === 'bad' ? theme.tokens.status.error : health.glow === 'warn' ? theme.tokens.status.warning : theme.tokens.status.success;
  const ring = (values: number[] | undefined) => BANDS.map((b, i) => ({ value: values?.[i] ?? 0, color: colors[b] }));
  return <View style={{ width: SIZE, height: SIZE, alignItems: 'center', justifyContent: 'center' }}>
    <View style={{ position: 'absolute', width: SIZE - 14, height: SIZE - 14, borderRadius: RADIUS.full,
      backgroundColor: withAlpha(glow, 0.16), boxShadow: `0 0 16px ${withAlpha(glow, 0.55)}` }} />
    <View style={{ position: 'absolute', width: SIZE, height: SIZE }}>
      <Svg width={SIZE} height={SIZE}>
        <RingArcs cx={SIZE / 2} r={29.5} width={4.6} parts={ring(bands?.mem)} />
        <RingArcs cx={SIZE / 2} r={21.5} width={4.6} parts={ring(bands?.cpu)} />
      </Svg>
    </View>
    <HangarMark size={26} color={theme.tokens.text.primary} />
    {health.bad > 0 ? <View style={{ position: 'absolute', top: -2, right: -4, minWidth: 22, height: 22, borderRadius: RADIUS.full,
      paddingHorizontal: SPACE[1], alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.status.error }}>
      <Text style={{ color: INK.onAccent, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.bold }}>{health.bad}</Text>
    </View> : null}
  </View>;
}

export function HealthIconAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const [measured, setMeasured] = useState(false);
  const focused = useIsFocused();
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (!focused || !active) return;
    const check = () => stage.current?.measureInWindow((x, y, w, height) => {
      setMeasured(true);
      setVisible(height > 0 && w > 0 && y < window.height && y + height > 0 && x < window.width && x + w > 0);
    });
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [focused, active, window.height, window.width]);
  const still = reduced || !active || !focused || !visible;
  // Antes da primeira medida o roteiro ainda não começou: o quadro é o do começo, não o parado do fim.
  const scripted = useScriptStep(AT, CYCLE, STILL, still);
  const memory = memoryAt(reduced || measured ? scripted : 0);
  // Um retrato por degrau: os blocos em `memo` só redesenham quando a memória muda.
  const snap = useMemo(() => sample(memory), [memory]);
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <View style={styles.rail}><Glyph snap={snap} /></View>
    <Animated.View key={snap.attention[0]?.severity ?? 'ok'} entering={still ? undefined : FadeIn.duration(240)}>
      <HealthCard attention={snap.attention} onJump={noop} />
    </Animated.View>
    {snap.pc ? <HangarPartsCard pc={snap.pc} /> : null}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  // Altura do quadro com o aviso: o cartão não pula entre os passos.
  stage: { minHeight: 560, padding: theme.base.space[2], gap: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  rail: { alignItems: 'center', paddingVertical: theme.base.space[3] },
}));
