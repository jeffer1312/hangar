import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AccessibilityInfo, AppState, Keyboard, View, useWindowDimensions } from 'react-native';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { router, usePathname } from 'expo-router';
import { runStep, stepStalled, tourListsReady, tourTarget, type TourHomeMode, type TourStep, type TourTarget } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { listedRows } from '../bench/listedSessions';
import { useAparencia } from '../../stores/aparencia';
import { useTabletLandscape } from '../tablet/layout';
import {
  addTips, dropStalledStep, dropTip, leaveTips, nextInTips, planTour, setTipsOff, skipTips, startTips, syncTour, tipSeen, tipShown, tourChoice, useTour,
} from './store';
import { anchorNode, pageScroller, useAnchors } from './anchors';
import { tipsOfPage, type TipRun } from './tipRun';
import { TourBalloon, tourText, type BalloonAction } from './TourBalloon';
import { placeBalloon, visiblePart, type Rect } from './placement';
import * as m from '@hangar/core/src/paraglide/messages';


const MARGIN = 16;
const GAP = 12;
const RING = 4;
const MAX_WIDTH = 320;
// Passo cuja peça não aparece por este tempo na tela dele (sessões ocultas, linha fora da rolagem) vira dica e o tour segue.
const STALL_MS = 4000;
// Fora das páginas que avisam a rolagem, a peça é medida de novo neste intervalo: um pai que se move a leva junto.
const REMEASURE_MS = 500;
// A página assenta (entrada, leitura) antes de a primeira dica começar.
const TIPS_START_MS = 500;
// Peça que some por menos que isto só foi redesenhada: a pessoa continua na página.
const TIP_LEFT_MS = 600;
// Fim da troca de tela ou da rolagem pedida.
const SETTLE_MS = 350;
// Faixa de baixo onde pode haver barra de abas: a peça atrás dela não conta como à vista.
const TAB_BAR = 64;
const NO_TIPS: TourStep[] = [];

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

  const scrolls = useAnchors((s) => s.scrolls);
  const tipRun = useTour((s) => s.tipRun);
  const visible = useMemo(() => new Set(onScreen), [onScreen]);
  // Página que rola mostra as dicas em sequência; nas outras telas, uma por vez.
  const target = useMemo(() => tourTarget(run, tips, visible, progress, false, tipsHeld || scrolls || !!tipRun),
    [run, tips, visible, progress, tipsHeld, scrolls, tipRun]);
  useTipSequence({ enabled, blocked: tipsHeld || !!target, scrolls, visible });

  if (!enabled) return null;
  if (target) return <TourLayer key={`${target.kind}:${target.step.id}`} {...targetBalloon(target)} />;
  const tip = tipRun?.tips[tipRun.index];
  if (!tipRun || !tip || !visible.has(tip.anchor)) return null;
  return <TourLayer key={`tip:${tip.id}`} {...tipRunBalloon(tipRun, tip)} travels={!!tipRun.page} onShown={tipShown} />;
}

/** Começa, acompanha e encerra a sequência de dicas da página em foco. */
function useTipSequence({ enabled, blocked, scrolls, visible }: { enabled: boolean; blocked: boolean; scrolls: boolean; visible: ReadonlySet<string> }) {
  const tips = useTour((s) => s.tips);
  const progress = useTour((s) => s.progress);
  const tipRun = useTour((s) => s.tipRun);
  const tipPage = useAnchors((s) => s.tipPage);
  const pathname = usePathname();
  const path = useRef(pathname);
  path.current = pathname;

  const found = useMemo(() => (enabled && scrolls ? tipsOfPage(tips, tipPage?.ids ?? null, visible, progress) : NO_TIPS),
    [enabled, scrolls, tips, tipPage, visible, progress]);
  const foundKey = found.map((tip) => tip.id).join('|');
  const latest = useRef(found);
  latest.current = found;
  const running = !!tipRun;
  // Ninguém é levado a outra tela sem tocar em nada: a sequência espera a pessoa estar onde mora a primeira dica por ver.
  const away = !!tipPage && !!found.length && tipPage.at(found[0].id) !== pathname;
  useEffect(() => {
    if (blocked || running || away || !foundKey) return;
    const timer = setTimeout(() => startTips(latest.current, tipPage), TIPS_START_MS);
    return () => clearTimeout(timer);
  }, [blocked, running, away, foundKey, tipPage]);

  const tip = tipRun?.tips[tipRun.index] ?? null;
  const shown = !!tipRun?.shown;
  const page = tipRun?.page ?? null;
  const here = !!tip && visible.has(tip.anchor);
  useEffect(() => { if (enabled && tip && page && !shown) page.open(tip.id, path.current); }, [enabled, tip?.id, page]);
  useEffect(() => {
    if (!enabled || !tip || shown) return;
    const timer = setTimeout(() => dropTip(!page || page.owns(path.current)), STALL_MS);
    return () => clearTimeout(timer);
  }, [enabled, tip?.id, shown, page]);
  useEffect(() => {
    // Sem `page`, a peça que sumiu antes do balão não volta: nada leva a pessoa até ela.
    if (!tip || here || (!shown && page)) return;
    const timer = setTimeout(() => (shown ? leaveTips() : dropTip(true, true)), TIP_LEFT_MS);
    return () => clearTimeout(timer);
  }, [tip?.id, here, shown, page]);
  useEffect(() => { if (here && !page) addTips(latest.current); }, [here, page, foundKey]);
}

interface Balloon { step: TourStep; tag: string; tip: boolean; fresh: boolean; waiting: boolean; actions: BalloonAction[] }

const closeTip = (off: () => void): BalloonAction => ({ label: m.native_tour_tips_off(), onPress: () => { off(); setTipsOff(true); } });

function targetBalloon(target: TourTarget): Balloon {
  const { step } = target;
  if (target.kind === 'step') {
    const { n, total, fresh } = target;
    return {
      step, tip: false, fresh, waiting: !fresh, tag: fresh ? m.native_tour_new_tag() : m.native_tour_progress({ n, total }),
      actions: fresh
        // Quem já viu o tour recebe só o passo novo: um "Entendi" basta.
        ? [{ label: m.native_tour_tip_ok(), primary: true, onPress: () => tourChoice('next') }]
        : [
          { label: n === total ? m.mobile_tour_done() : m.native_tour_skip(), primary: true, onPress: () => tourChoice('next') },
          ...(n > 1 ? [{ label: m.native_tour_back(), onPress: () => tourChoice('back') }] : []),
          { label: m.native_tour_skip_all(), onPress: () => tourChoice('skipTour') },
        ],
    };
  }
  const { route } = step;
  const seen = () => tipSeen(step.id);
  return {
    step, tip: true, fresh: false, waiting: false, tag: m.native_tour_tip_tag(),
    actions: route
      // Dica de uma tela que se abre pela peça: abrir já leva até ela; a dica não volta nos dois casos.
      ? [
        { label: m.mobile_tour_tip_open(), primary: true, onPress: () => { seen(); router.push(route as never); } },
        { label: m.native_tour_tip_ok(), onPress: seen },
        closeTip(seen),
      ]
      : [{ label: m.native_tour_tip_ok(), primary: true, onPress: seen }, closeTip(seen)],
  };
}

function tipRunBalloon({ tips, index }: TipRun, step: TourStep): Balloon {
  const base = { step, tip: true, fresh: false, waiting: false };
  if (tips.length === 1) return { ...base, tag: m.native_tour_tip_tag(), actions: [{ label: m.native_tour_tip_ok(), primary: true, onPress: nextInTips }, closeTip(skipTips)] };
  return {
    ...base, tag: m.native_tour_progress({ n: index + 1, total: tips.length }),
    actions: index + 1 === tips.length
      ? [{ label: m.native_tour_tip_ok(), primary: true, onPress: nextInTips }]
      : [{ label: m.mobile_tour_tips_next(), primary: true, onPress: nextInTips }, { label: m.mobile_tour_tips_skip(), onPress: skipTips }],
  };
}

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

/** Quanto da peça precisa estar à vista: ela inteira ou, se for maior que a tela, metade da faixa. */
const inBand = (rect: Rect, top: number, bottom: number) =>
  Math.min(rect.y + rect.height, bottom) - Math.max(rect.y, top) >= Math.min(rect.height - 1, (bottom - top) / 2);

/** `travels`: a dica troca de aba ou empilha tela, e a peça só é medida com a troca terminada. */
function TourLayer({ step, tag, tip, fresh, waiting, actions, travels = false, onShown }: Balloon & { travels?: boolean; onShown?: () => void }) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const reduced = useReducedMotion();
  const { width: W, height: H } = useWindowDimensions();
  const moved = useAnchors((s) => s.moved);
  const scrolls = useAnchors((s) => s.scrolls);
  const [rect, setRect] = useState<Rect | null>(null);
  const [height, setHeight] = useState(0);
  const [keyboardTop, setKeyboardTop] = useState<number | null>(() => Keyboard.isVisible() ? Keyboard.metrics()?.screenY ?? null : null);
  // No Android a janela pode começar abaixo da barra de status, e a camada não: a peça é desenhada descontando a origem dela.
  const layer = useRef<View>(null);
  const [origin, setOrigin] = useState({ x: 0, y: 0 });
  const [arrived, setArrived] = useState(!travels);
  const [settled, setSettled] = useState(false);
  const scrolling = useRef<ReturnType<typeof setTimeout> | null>(null);
  const { anchor } = step;
  const bandTop = pageScroller()?.top() ?? 0;
  const bandBottom = scrolls ? H - insets.bottom - TAB_BAR : H;

  const measure = useCallback(() => {
    const node = anchorNode(anchor);
    if (!node) { setRect(null); return; }
    node.measureInWindow((x, y, width, h) => setRect((prev) => {
      if (!(width > 0 && h > 0)) return null;
      // Mesma posição não redesenha: a medida repetida só pinta quando algo andou.
      return prev && prev.x === x && prev.y === y && prev.width === width && prev.height === h ? prev : { x, y, width, height: h };
    }));
  }, [anchor]);
  useEffect(() => { if (arrived) measure(); }, [measure, arrived, moved, settled, W, H]);
  useEffect(() => {
    if (arrived) return;
    const timer = setTimeout(() => setArrived(true), SETTLE_MS);
    return () => clearTimeout(timer);
  }, [arrived]);
  useEffect(() => {
    // A peça sobe e desce com o teclado.
    const subs = [
      Keyboard.addListener('keyboardDidShow', (event) => { setKeyboardTop(event.endCoordinates.screenY); measure(); }),
      Keyboard.addListener('keyboardDidHide', () => { setKeyboardTop(null); measure(); }),
    ];
    const timer = scrolls ? null : setInterval(measure, REMEASURE_MS);
    return () => { if (timer) clearInterval(timer); subs.forEach((s) => s.remove()); };
  }, [measure, scrolls]);

  // A página rola até a peça uma vez, e só com ela parada o balão aparece.
  useEffect(() => {
    if (settled || scrolling.current || !rect) return;
    const scroller = pageScroller();
    if (!scroller || inBand(rect, bandTop, bandBottom)) { setSettled(true); return; }
    const tall = rect.height + MARGIN * 2 > bandBottom - bandTop;
    const dy = rect.y < bandTop || tall ? rect.y - MARGIN - bandTop : rect.y + rect.height + MARGIN - bandBottom;
    scroller.by(dy, !reduced);
    scrolling.current = setTimeout(() => setSettled(true), SETTLE_MS);
  }, [rect, settled, bandTop, bandBottom, reduced]);
  useEffect(() => () => { if (scrolling.current) clearTimeout(scrolling.current); }, []);

  const { title, body } = tourText(step.id);
  const bottom = Math.min(H - insets.bottom, bandBottom, keyboardTop ?? H);
  // Peça maior que a tela: o anel e o balão seguem só o pedaço à mostra.
  const part = rect && visiblePart(rect, W, Math.max(insets.top, bandTop), bottom);
  const visible = settled && !!rect && !!part && inBand(rect, bandTop, bandBottom);
  useEffect(() => {
    if (!visible) return;
    onShown?.();
    AccessibilityInfo.announceForAccessibility(`${title}. ${body}`);
  }, [visible, title, body]);

  // Sem a peça à vista nada escurece: a pessoa rolou para longe, ou ela não coube.
  if (!visible) return null;
  const hole = { x: part.x - origin.x - RING, y: part.y - origin.y - RING, w: part.width + RING * 2, h: part.height + RING * 2 };
  const width = Math.min(MAX_WIDTH, W - MARGIN * 2);
  const left = clamp(hole.x + hole.w / 2 - width / 2, MARGIN, W - MARGIN - width);
  const { top, side } = placeBalloon({ y: hole.y, height: hole.h }, height || 200, insets.top, bottom - origin.y, GAP);
  const arrowX = clamp(hole.x + hole.w / 2 - left - 7, MARGIN, width - MARGIN - 14);

  const shade = (style: object) => <View pointerEvents="none" style={[styles.shade, style]} />;

  // Escurece em volta da peça sem cobri-la: o toque nela é a ação que faz o tour andar.
  return <View ref={layer} collapsable={false} style={StyleSheet.absoluteFill} pointerEvents="box-none"
    onLayout={() => layer.current?.measureInWindow((x, y) => setOrigin({ x: x || 0, y: y || 0 }))}>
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
      <TourBalloon tip={tip} fresh={fresh} title={title} body={body} waiting={waiting} tag={tag}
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
