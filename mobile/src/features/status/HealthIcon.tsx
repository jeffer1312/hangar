import { Suspense, lazy, useCallback, useContext, useMemo, useState } from 'react';
import { Animated, Easing, Pressable, View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { useUnistyles } from 'react-native-unistyles';
import { healthOf, railMachines } from '@hangar/core';
import { loopCurve, useNativeLoop } from '../../ui/useNativeLoop';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { haptic } from '../../ui/haptics';
import { useTourAnchor } from '../tour/TourAnchor';
import { RADIUS, SPACE } from '../../theme/scale';
import { useSessions } from '../../stores/sessions';
import { HealthGlyph, type GlyphDims } from './StatusParts';
import { bandsOf, healthTitle } from './format';
import { STATUS_PREVIEW, useDownServerIds, usePreviewPeers, useServersStatus, useStatus, useStatusServers } from './useStatus';
import { mergedHealth, railItems, useServerRailItems } from './machines';
import * as m from '@hangar/core/src/paraglide/messages';

// Carregado na primeira abertura: o painel (e o teclado do AnchoredPanel) só nasce quando alguém o pede.
const HealthPanel = lazy(() => import('./HealthPanel').then((mod) => ({ default: mod.HealthPanel })));

const SIZE = 36;

const DIMS: GlyphDims = { size: SIZE, glow: SIZE - SPACE[2], blur: 10, outer: 16.5, inner: 12, stroke: 2.6, mark: 14,
  badge: { top: SPACE[0.5], right: 0, side: 18, text: 'xxxs' } };

const spread = Easing.inOut(Easing.quad);
const shockOpacity = (t: number) => 0.9 * (1 - spread(t));
const shockScale = (t: number) => 0.9 + 0.7 * spread(t);

/** Anel que se espalha em volta do ícone enquanto o servidor não responde: a única animação contínua dele. */
function Shock({ color }: { color: string }) {
  const reduced = useReducedMotion();
  const covered = useContext(WorkingMarkPaused);
  const t = useNativeLoop(!reduced && !covered, 1600);
  const style = useMemo(() => ({ opacity: loopCurve(t, shockOpacity), transform: [{ scale: loopCurve(t, shockScale) }] }), [t]);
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
  const servers = useStatusServers();
  const previewMode = STATUS_PREVIEW && servers.length === 0;
  const activeServer = servers[0];
  const { view, retry, serverId } = useStatus('icon', !covered, activeServer?.id);
  const anchor = useTourAnchor(tour ? 'health-icon' : null);
  const [node, setNode] = useState<View | null>(null);
  // A mesma função em todo retrato: uma nova faria o React soltar e prender a peça a cada leitura.
  const anchorRef = anchor.ref;
  const setRef = useCallback((v: View | null) => { anchorRef(v); setNode(v); }, [anchorRef]);
  const [open, setOpen] = useState(false);
  // O painel só nasce na primeira abertura.
  const [opened, setOpened] = useState(false);
  const [pressing, setPressing] = useState(false);
  // Fechado, o servidor manda só o que o ícone lê; o painel pede o leve já no dedo encostado, para abrir preenchido.
  // Com a rede lenta ele carrega até o leve chegar, nunca com blocos vazios.
  const { view: panelView } = useStatus('panel', !covered && (open || pressing), activeServer?.id);
  const snap = view.kind === 'ok' ? view.snap : undefined;
  const health = snap ? healthOf(snap) : undefined;
  const down = view.kind === 'down';
  const downIds = useDownServerIds(servers);
  const otherOnline = useMemo(() => servers.filter((s) => s.id !== activeServer?.id && !downIds.has(s.id)), [servers, activeServer?.id, downIds]);
  // As outras máquinas próprias do app: lidas direto em cada servidor, sem depender do `peers.json` nem de o ativo estar de pé.
  const { peers, iconPeers, reload } = useServersStatus(otherOnline, { mode: open || pressing ? 'panel' : 'icon', every: open ? 10_000 : 25_000, active: !covered && !previewMode });
  // O ícone usa `iconPeers` para não piscar o selo enquanto o painel espera o retrato `panel`; o painel usa `peers`.
  const serverIconItems = useServerRailItems(servers, activeServer?.id, activeServer?.id, view, iconPeers, downIds);
  const serverItems = useServerRailItems(servers, activeServer?.id, activeServer?.id, panelView, peers, downIds);
  const previewIds = useMemo(
    () => (previewMode && snap ? railMachines(snap)?.filter((mc) => !mc.this_machine && mc.state === 'ok').map((mc) => mc.id) ?? [] : []),
    [previewMode, snap],
  );
  const { peers: previewPeers, reload: reloadPreview } = usePreviewPeers(previewIds, { every: open ? 10_000 : 25_000, active: !covered && previewMode });
  const previewItems = useMemo(() => (previewMode && snap ? railItems(snap, previewPeers) : null), [previewMode, snap, previewPeers]);
  const iconItems = previewMode ? previewItems : serverIconItems;
  const items = previewMode ? previewItems : serverItems;
  const onReload = previewMode ? reloadPreview : reload;
  const bands = snap && !down ? bandsOf(snap) : null;
  // Com problema noutra máquina, o leitor de tela diz em qual.
  const { badge, glow, where } = mergedHealth(health, iconItems, down);
  const state = down ? m.status_dot_down() : where || (health ? healthTitle(health) : '');
  const reconnect = useCallback(() => { useSessions.getState().reconnect(); }, []);
  return <>
    <Pressable
      ref={setRef}
      onLayout={anchor.onLayout}
      collapsable={false}
      disabled={view.kind === 'none'}
      onPressIn={() => setPressing(true)}
      onPressOut={() => setPressing(false)}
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
      <HealthPanel open={open} anchor={node} view={panelView} serverId={serverId} items={items} onRetry={retry} onReconnect={reconnect} onReload={onReload} onClose={() => setOpen(false)} onNavigate={onNavigate} />
    </Suspense> : null}
  </>;
}
