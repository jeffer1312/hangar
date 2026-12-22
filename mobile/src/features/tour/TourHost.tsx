import { useEffect, useMemo, useRef, useState } from 'react';
import { AccessibilityInfo, AppState, Keyboard, View, useWindowDimensions } from 'react-native';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { router } from 'expo-router';
import { runStep, stepStalled, tourListsReady, tourTarget, type TourHomeMode, type TourTarget } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { listedRows } from '../bench/listedSessions';
import { useAparencia } from '../../stores/aparencia';
import { useTabletLandscape } from '../tablet/layout';
import { dropStalledStep, planTour, setTipsOff, syncTour, tipSeen, tourChoice, useTour } from './store';
import { anchorNode, useAnchors } from './anchors';
import { TourBalloon, tourText, type BalloonAction } from './TourBalloon';
import { placeBalloon, visiblePart, type Rect } from './placement';
import * as m from '@hangar/core/src/paraglide/messages';

const MARGIN = 16;
const GAP = 12;
const RING = 4;
const MAX_WIDTH = 320;
// Passo cuja peça não aparece por este tempo na tela dele (sessões ocultas, linha fora da rolagem) vira dica e o tour segue.
const STALL_MS = 4000;
// Com o balão aberto a peça é medida de novo neste intervalo: um pai que se move (aviso que some, animação) a leva junto.
const REMEASURE_MS = 500;

/** Quantas sessões a tela inicial mostra e o modo dela: o que decide os passos que cabem. */
export function useTourScope(): { count: number; home: TourHomeMode } {
  const allRows = useSessions((s) => listedRows(s.rows).filter((r) => r.state !== 'dead').length);
  const homeRows = useAnchors((s) => s.homeRows);
  const tablet = useTabletLandscape();
  const homeScreen = useAparencia((s) => s.homeScreen);
  const home: TourHomeMode = tablet ? 'tablet' : homeScreen;
  // A lista da tela inicial diz quantas linhas desenha; sem ela montada, vale a contagem da lista inteira.
  return { count: home === 'sessions' && homeRows !== null ? homeRows : allRows, home };
}

/** Planeja o tour e escolhe o balão da vez; o desenho só monta quando há balão com a peça na tela. */
export function TourHost({ enabled }: { enabled: boolean }) {
  const serverKey = useServers((s) => `${s.ready && s.vaultReadable}|${s.servers.map((x) => `${x.id}:${x.baseUrl}`).join('|')}`);
  const listsReady = useSessions((s) => tourListsReady(s.byServer));
  const loadedKey = useSessions((s) => s.byServer.filter((b) => b.loaded).map((b) => b.server.id).join('|'));
  const { count, home } = useTourScope();
  const synced = useTour((s) => s.synced);
  const planned = useTour((s) => s.planned);
  const run = useTour((s) => s.run);
  const tips = useTour((s) => s.tips);
  const onScreen = useAnchors((s) => s.onScreen);
  const progress = useTour((s) => s.progress);
  const tipsHeld = useTour((s) => s.tipsHeld);

  useEffect(() => { if (enabled) void syncTour(); }, [enabled, serverKey]);
  // Sem resposta ainda: tenta de novo quando uma lista chega ou o app volta à frente.
  useEffect(() => { if (enabled && !synced && loadedKey) void syncTour(); }, [enabled, synced, loadedKey]);
  useEffect(() => {
    if (!enabled || synced) return;
    // Leitura do visto que falhou tenta de novo sozinha, sem esperar o app voltar à frente.
    const timers = [5_000, 15_000, 30_000].map((ms) => setTimeout(() => { void syncTour(); }, ms));
    return () => timers.forEach(clearTimeout);
  }, [enabled, synced]);
  useEffect(() => {
    if (!enabled || synced) return;
    const sub = AppState.addEventListener('change', (state) => { if (state === 'active') void syncTour(); });
    return () => sub.remove();
  }, [enabled, synced]);
  useEffect(() => {
    if (enabled && listsReady && !planned) planTour(count, home);
  }, [enabled, listsReady, planned, synced, count, home]);

  const pending = run ? runStep(run) : null;
  // Só conta o tempo com a pessoa na tela do passo e a peça dele ausente; fora dela o passo espera.
  const waiting = !!pending && stepStalled(pending, new Set(onScreen));
  useEffect(() => {
    if (!enabled || !waiting) return;
    const timer = setTimeout(dropStalledStep, STALL_MS);
    return () => clearTimeout(timer);
  }, [enabled, waiting, pending?.id]);

  const target = useMemo(() => tourTarget(run, tips, new Set(onScreen), progress, false, tipsHeld), [run, tips, onScreen, progress, tipsHeld]);

  if (!enabled || !target) return null;
  return <TourLayer key={`${target.kind}:${target.step.id}`} target={target} />;
}

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

function TourLayer({ target }: { target: TourTarget }) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const reduced = useReducedMotion();
  const { width: W, height: H } = useWindowDimensions();
  const moved = useAnchors((s) => s.moved);
  const [rect, setRect] = useState<Rect | null>(null);
  const [height, setHeight] = useState(0);
  const [keyboardTop, setKeyboardTop] = useState<number | null>(() => Keyboard.isVisible() ? Keyboard.metrics()?.screenY ?? null : null);
  const layer = useRef<View>(null);
  const anchor = target.step.anchor;

  useEffect(() => {
    const node = anchorNode(anchor);
    if (!node) { setRect(null); return; }
    // A peça e a camada saem da mesma medida: no Android a janela pode começar abaixo da barra de status, e a camada não.
    const measure = () => layer.current?.measureInWindow((left, top) => node.measureInWindow((windowX, windowY, width, h) => setRect((prev) => {
      const x = windowX - left, y = windowY - top;
      if (!(width > 0 && h > 0)) return null;
      // Mesma posição não redesenha: a medida periódica só pinta quando algo andou.
      return prev && prev.x === x && prev.y === y && prev.width === width && prev.height === h ? prev : { x, y, width, height: h };
    })));
    measure();
    // A peça sobe e desce com o teclado.
    const subs = [
      Keyboard.addListener('keyboardDidShow', (event) => { setKeyboardTop(event.endCoordinates.screenY); measure(); }),
      Keyboard.addListener('keyboardDidHide', () => { setKeyboardTop(null); measure(); }),
    ];
    const timer = setInterval(measure, REMEASURE_MS);
    return () => { clearInterval(timer); subs.forEach((s) => s.remove()); };
  }, [anchor, moved, W, H]);

  const { title, body } = tourText(target.step.id);
  const bottom = Math.min(H - insets.bottom, keyboardTop ?? H);
  const shown = rect && visiblePart(rect, W, insets.top, bottom);
  const visible = shown !== null;
  useEffect(() => { if (visible) AccessibilityInfo.announceForAccessibility(`${title}. ${body}`); }, [visible, title, body]);

  // A camada fica montada sem a peça à vista: é ela que dá a origem da medida, e o balão surge quando a rolagem chega lá.
  if (!shown) return <View ref={layer} collapsable={false} style={StyleSheet.absoluteFill} pointerEvents="none" />;
  const hole = { x: shown.x - RING, y: shown.y - RING, w: shown.width + RING * 2, h: shown.height + RING * 2 };
  const width = Math.min(MAX_WIDTH, W - MARGIN * 2);
  const left = clamp(hole.x + hole.w / 2 - width / 2, MARGIN, W - MARGIN - width);
  const { top, side } = placeBalloon({ y: hole.y, height: hole.h }, height || 200, insets.top, bottom, GAP);
  const arrowX = clamp(hole.x + hole.w / 2 - left - 7, MARGIN, width - MARGIN - 14);

  const actions: BalloonAction[] = target.kind === 'step'
    ? target.fresh
      // Quem já viu o tour recebe só o passo novo: um "Entendi" basta.
      ? [{ label: m.native_tour_tip_ok(), primary: true, onPress: () => tourChoice('next') }]
      : [
        { label: target.n === target.total ? m.mobile_tour_done() : m.native_tour_skip(), primary: true, onPress: () => tourChoice('next') },
        ...(target.n > 1 ? [{ label: m.native_tour_back(), onPress: () => tourChoice('back') }] : []),
        { label: m.native_tour_skip_all(), onPress: () => tourChoice('skipTour') },
      ]
    : target.step.route
      // Dica de uma tela que se abre pela peça: abrir já leva até ela; a dica não volta nos dois casos.
      ? [
        { label: m.mobile_tour_tip_open(), primary: true, onPress: () => { tipSeen(target.step.id); router.push(target.step.route as never); } },
        { label: m.native_tour_tip_ok(), onPress: () => tipSeen(target.step.id) },
        { label: m.native_tour_tips_off(), onPress: () => { tipSeen(target.step.id); setTipsOff(true); } },
      ]
      : [
        { label: m.native_tour_tip_ok(), primary: true, onPress: () => tipSeen(target.step.id) },
        { label: m.native_tour_tips_off(), onPress: () => { tipSeen(target.step.id); setTipsOff(true); } },
      ];
  const shade = (style: object) => <View pointerEvents="none" style={[styles.shade, style]} />;

  // Escurece em volta da peça sem cobri-la: o toque nela é a ação que faz o tour andar.
  return <View ref={layer} collapsable={false} style={StyleSheet.absoluteFill} pointerEvents="box-none">
    {shade({ top: 0, left: 0, width: W, height: Math.max(0, hole.y) })}
    {shade({ top: hole.y + hole.h, left: 0, width: W, height: Math.max(0, H - hole.y - hole.h) })}
    {shade({ top: hole.y, left: 0, width: Math.max(0, hole.x), height: hole.h })}
    {shade({ top: hole.y, left: hole.x + hole.w, width: Math.max(0, W - hole.x - hole.w), height: hole.h })}
    <View pointerEvents="none" style={[styles.ring, { top: hole.y, left: hole.x, width: hole.w, height: hole.h, borderColor: theme.tokens.accent.base }]} />
    <Animated.View entering={reduced ? undefined : FadeIn.duration(180)} exiting={reduced ? undefined : FadeOut.duration(120)}
      style={[styles.place, { top, left, width }]}
      onLayout={(e) => setHeight(e.nativeEvent.layout.height)}>
      {/* A opacidade fica fora da vista animada: a entrada do Reanimated sobrescreve a dela, e o balão sumia. */}
      <View style={{ opacity: height ? 1 : 0 }}>
      <TourBalloon tip={target.kind === 'tip'} fresh={target.kind === 'step' && target.fresh} title={title} body={body}
        waiting={target.kind === 'step' && !target.fresh}
        tag={target.kind === 'tip' ? m.native_tour_tip_tag() : target.fresh ? m.native_tour_new_tag() : m.native_tour_progress({ n: target.n, total: target.total })}
        arrow={side === 'below' ? 'up' : side === 'above' ? 'down' : null} arrowX={arrowX} actions={actions} />
      </View>
    </Animated.View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  shade: { position: 'absolute', backgroundColor: 'rgba(0,0,0,0.45)' },
  ring: { position: 'absolute', borderWidth: 2, borderRadius: theme.base.radius.md },
  place: { position: 'absolute' },
}));
