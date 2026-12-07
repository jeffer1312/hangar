import { Suspense, lazy, useCallback, useContext, useEffect, useState } from 'react';
import { Pressable, View } from 'react-native';
import Animated, { cancelAnimation, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming } from 'react-native-reanimated';
import { useUnistyles } from 'react-native-unistyles';
import { healthOf } from '@hangar/core';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { haptic } from '../../ui/haptics';
import { useTourAnchor } from '../tour/TourAnchor';
import { RADIUS, SPACE } from '../../theme/scale';
import { HealthGlyph, type GlyphDims } from './StatusParts';
import { bandsOf, healthTitle } from './format';
import { usePeerStatus, useStatus } from './useStatus';
import { peerIds, railItems, remoteBad } from './machines';
import * as m from '@hangar/core/src/paraglide/messages';

// Carregado na primeira abertura: o painel (e o teclado do AnchoredPanel) só nasce quando alguém o pede.
const HealthPanel = lazy(() => import('./HealthPanel').then((mod) => ({ default: mod.HealthPanel })));

const SIZE = 36;

const DIMS: GlyphDims = { size: SIZE, glow: SIZE - SPACE[2], blur: 10, outer: 16.5, inner: 12, stroke: 2.6, mark: 14,
  badge: { top: SPACE[0.5], right: 0, side: 18, text: 'xxxs' } };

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
 * vermelho conta só problema sério de agora; o toque abre o resumo. `tour` registra a peça da dica;
 * `onNavigate` roda quando o painel leva a outra tela (na gaveta, fecha a gaveta).
 */
export function HealthIcon({ tour = false, markColor, onNavigate }: { tour?: boolean; markColor?: string; onNavigate?: () => void }) {
  const { theme } = useUnistyles();
  // Tela coberta (conversa por cima da inicial): o ícone solta a conexão.
  const covered = useContext(WorkingMarkPaused);
  const { view, retry, serverId, server, live } = useStatus('icon', !covered);
  const anchor = useTourAnchor(tour ? 'health-icon' : null);
  const [node, setNode] = useState<View | null>(null);
  // A mesma função em todo retrato: uma nova faria o React soltar e prender a peça a cada leitura.
  const anchorRef = anchor.ref;
  const setRef = useCallback((v: View | null) => { anchorRef(v); setNode(v); }, [anchorRef]);
  const [open, setOpen] = useState(false);
  // O painel só nasce na primeira abertura.
  const [opened, setOpened] = useState(false);
  const snap = view.kind === 'ok' ? view.snap : undefined;
  const health = snap ? healthOf(snap) : undefined;
  const down = view.kind === 'down';
  // As outras máquinas: a cada 10 s com o painel aberto, a cada 30 s com ele fechado, só enquanto o ícone lê o daqui.
  const { peers, reload } = usePeerStatus(server, peerIds(snap), { light: true, every: open ? 10_000 : 30_000, active: !covered && !!live && !!snap });
  const items = snap ? railItems(snap, peers) : null;
  const elsewhere = remoteBad(items);
  const bands = snap && !down ? bandsOf(snap) : null;
  const glow = down || elsewhere > 0 ? 'bad' : health?.glow ?? null;
  const bad = (health?.bad ?? 0) + elsewhere;
  const badge = down ? '!' : bad > 0 ? String(bad) : null;
  // Com problema noutra máquina, o leitor de tela diz em qual.
  const where = elsewhere > 0 && items ? items.filter((it) => it.bad > 0)
    .map((it) => (it.bad === 1 ? m.mobile_status_bad_at_one({ name: it.label }) : m.mobile_status_bad_at({ count: String(it.bad), name: it.label }))).join(', ') : '';
  const state = down ? m.status_dot_down() : where || (health ? healthTitle(health) : '');
  return <>
    <Pressable
      ref={setRef}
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
      <HealthGlyph dims={DIMS} glow={glow} bands={bands} badge={badge} markColor={markColor}>
        {down ? <Shock color={theme.tokens.status.error} /> : null}
      </HealthGlyph>
    </Pressable>
    {opened ? <Suspense fallback={null}>
      <HealthPanel open={open} anchor={node} view={view} serverId={serverId} items={items} onRetry={retry} onReload={reload} onClose={() => setOpen(false)} onNavigate={onNavigate} />
    </Suspense> : null}
  </>;
}
