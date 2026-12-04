import { Suspense, lazy, useContext, useEffect, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { cancelAnimation, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming } from 'react-native-reanimated';
import Svg from 'react-native-svg';
import { useUnistyles } from 'react-native-unistyles';
import { healthOf } from '@hangar/core';
import { HangarMark } from '../../ui/HangarMark';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { haptic } from '../../ui/haptics';
import { useTourAnchor } from '../tour/TourAnchor';
import { withAlpha } from '../config/colors';
import { INK, RADIUS, SPACE } from '../../theme/scale';
import { RingArcs, useBandColors } from './StatusParts';
import { BANDS, bandsOf } from './format';
import { useStatus } from './useStatus';
import * as m from '../../paraglide/messages';

// Carregado na primeira abertura: o painel (e o teclado do AnchoredPanel) só nasce quando alguém o pede.
const HealthPanel = lazy(() => import('./HealthPanel').then((mod) => ({ default: mod.HealthPanel })));

const SIZE = 36;
const ZERO = [0, 0, 0];

/** Anel que se espalha em volta do ícone enquanto o servidor não responde: a única animação contínua dele. */
function Shock({ color }: { color: string }) {
  const reduced = useReducedMotion();
  const covered = useContext(WorkingMarkPaused);
  const t = useSharedValue(0);
  useEffect(() => {
    if (reduced || covered) { cancelAnimation(t); t.value = 0; return; }
    t.value = withRepeat(withTiming(1, { duration: 1600 }), -1, false);
    return () => cancelAnimation(t);
  }, [reduced, covered, t]);
  const style = useAnimatedStyle(() => ({ opacity: 0.9 * (1 - t.value), transform: [{ scale: 0.9 + 0.7 * t.value }] }));
  return <Animated.View pointerEvents="none" style={[{ position: 'absolute', width: SIZE, height: SIZE, borderRadius: RADIUS.full, borderWidth: 2, borderColor: color }, style]} />;
}

/**
 * Marca do Hangar com dois anéis: fora a memória do PC, dentro a CPU, nas três faixas. O número
 * vermelho conta só problema sério de agora; o toque abre o resumo. `tour` registra a peça da dica.
 */
export function HealthIcon({ tour = false, markColor }: { tour?: boolean; markColor?: string }) {
  const { theme } = useUnistyles();
  const colors = useBandColors();
  // Tela coberta (conversa por cima da inicial): o ícone solta a conexão.
  const covered = useContext(WorkingMarkPaused);
  const { view, retry, serverId } = useStatus('icon', !covered);
  const anchor = useTourAnchor(tour ? 'health-icon' : null);
  const [node, setNode] = useState<View | null>(null);
  const [open, setOpen] = useState(false);
  // O painel só nasce na primeira abertura.
  const [opened, setOpened] = useState(false);
  const snap = view.kind === 'ok' ? view.snap : undefined;
  const health = snap ? healthOf(snap) : undefined;
  const down = view.kind === 'down';
  const bands = snap && !down ? bandsOf(snap) : null;
  const glow = down || health?.glow === 'bad' ? theme.tokens.status.error : health?.glow === 'warn' ? theme.tokens.status.warning
    : health ? theme.tokens.status.success : null;
  const badge = down ? '!' : health && health.bad > 0 ? String(health.bad) : null;
  const ring = (values: number[]) => BANDS.map((b, i) => ({ value: values[i], color: colors[b] }));
  const state = down ? m.status_dot_down() : !health ? '' : health.bad === 1 ? m.status_pop_bad_one()
    : health.bad > 1 ? m.status_pop_bad({ count: String(health.bad) }) : health.glow === 'warn' ? m.status_pop_hot() : m.status_health_ok();
  return <>
    <Pressable
      ref={(v) => { anchor.ref(v as View | null); setNode(v as View | null); }}
      onLayout={anchor.onLayout}
      collapsable={false}
      disabled={view.kind === 'none'}
      onPress={() => { haptic.selection(); setOpened(true); setOpen((o) => !o); }}
      accessibilityRole="button"
      accessibilityLabel={m.status_icon_label()}
      accessibilityValue={state ? { text: state } : undefined}
      accessibilityState={{ expanded: open }}
      style={{ width: 44, height: 44, alignItems: 'center', justifyContent: 'center' }}
    >
      {glow ? <View pointerEvents="none" style={{ position: 'absolute', width: SIZE - SPACE[2], height: SIZE - SPACE[2], borderRadius: RADIUS.full,
        backgroundColor: withAlpha(glow, 0.16), boxShadow: `0 0 10px ${withAlpha(glow, 0.55)}` }} /> : null}
      {down ? <Shock color={theme.tokens.status.error} /> : null}
      <View pointerEvents="none" style={{ position: 'absolute', width: SIZE, height: SIZE }}>
        <Svg width={SIZE} height={SIZE}>
          <RingArcs cx={SIZE / 2} r={16.5} width={2.6} parts={ring(bands?.mem ?? ZERO)} />
          <RingArcs cx={SIZE / 2} r={12} width={2.6} parts={ring(bands?.cpu ?? ZERO)} />
        </Svg>
      </View>
      <HangarMark size={14} color={markColor ?? theme.tokens.text.primary} />
      {badge ? <View pointerEvents="none" style={{ position: 'absolute', top: SPACE[0.5], right: 0, minWidth: 18, height: 18, borderRadius: RADIUS.full,
        paddingHorizontal: SPACE[1], alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.status.error }}>
        <Text style={{ color: INK.onAccent, fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.bold }}>{badge}</Text>
      </View> : null}
    </Pressable>
    {opened ? <Suspense fallback={null}>
      <HealthPanel open={open} anchor={node} view={view} serverId={serverId} onRetry={retry} onClose={() => setOpen(false)} />
    </Suspense> : null}
  </>;
}
