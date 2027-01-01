import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import {
  AccessibilityInfo, ActivityIndicator, Platform, Pressable, Text, View, type AccessibilityActionEvent, type GestureResponderEvent,
} from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { VideoView, useVideoPlayer, type VideoPlayer, type VideoPlayerStatus } from 'expo-video';
import { SystemBars } from 'react-native-edge-to-edge';
import { Gesture, GestureDetector } from 'react-native-gesture-handler';
import Animated from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import Svg, { Path } from 'react-native-svg';
import { registrarDiag } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import { RootLayer } from '../../ui/RootLayer';
import { haptic } from '../../ui/haptics';
import { lockLandscape, reportLockFailure, unlockLandscape } from '../tablet/orientationLock';
import { useVoiceAudioState } from '../voice/audioSession';
import type { LightboxAction } from './LightboxParts';
import { barPosition, RATES, rateLabel, SKIP_S, videoClock } from './videoControls';
import { readyThumb } from './videoThumb';
import { useVideoZoom } from './zoom';

// Tocando, os controles somem depois deste tempo sem toque.
const HIDE_MS = 3000;
const DOUBLE_TAP_MS = 250;

interface VideoPageProps {
  uri: string;
  headers?: Record<string, string>;
  title: string;
  rate: number;
  onRate: (rate: number) => void;
  /** Salvar e compartilhar, que na tela cheia sobem para o topo; o visor em pé já os mostra embaixo. */
  actions: LightboxAction[];
}

// Só http(s): URL vinda do texto do assistente com outro esquema não chega ao player.
export function VideoPage(props: VideoPageProps) {
  if (!/^https?:\/\//i.test(props.uri)) {
    return <Text style={styles.message} accessibilityRole="alert">{m.visor_nao_carregou()}</Text>;
  }
  return <VideoStream {...props} />;
}

/** Largura sobre altura, lida do quadro: a faixa ignora a rotação do vídeo gravado em pé. */
async function readAspect(player: VideoPlayer, alive: () => boolean): Promise<number | null> {
  try {
    const [frame] = await player.generateThumbnailsAsync(0, { maxWidth: 160, maxHeight: 160 });
    return frame?.width && frame.height ? frame.width / frame.height : null;
  } catch (e) {
    // Fechar o visor antes do quadro libera o player no meio do pedido: não é falha.
    if (!alive()) return null;
    const message = e instanceof Error ? e.message : String(e);
    registrarDiag({ evento: 'anexos.video_aspect_failed', nivel: 'aviso', tela: 'anexos', codigo: 'video_aspect_failed', detalhe: message.slice(0, 300) });
    return null;
  }
}

// No Android o expo-video só marca "tela acesa" nas vistas que existem quando o vídeo começa: a da tela cheia nasce com
// ele tocando e a tela apagava. Desligar e ligar refaz a marca em todas.
function keepScreenOn(player: VideoPlayer) {
  if (Platform.OS !== 'android' || !player.playing) return;
  player.keepScreenOnWhilePlaying = false;
  player.keepScreenOnWhilePlaying = true;
}

// O player nativo pede o arquivo aos pedaços (Range) com o header do token: toca enquanto chega, sem
// baixar antes. Sair do visor ou trocar de mídia desmonta e libera o player; a voz ao vivo pausa, como
// no áudio.
function VideoStream({ uri, headers, title, rate, onRate, actions }: VideoPageProps) {
  // No iOS, com URL sem extensão (`/file?path=`), o cache do expo-video mistura dois arquivos e o vídeo
  // falha ao reabrir.
  const source = useMemo(() => ({ uri, headers, useCaching: Platform.OS !== 'ios' }), [uri, headers]);
  const player = useVideoPlayer(source, (p) => {
    p.timeUpdateEventInterval = 0.25;
    // No Android o padrão é falso, e a voz ficaria aguda em 2x.
    p.preservesPitch = true;
    if (!useVoiceAudioState.getState().voiceActive) p.play();
  });
  const [status, setStatus] = useState<{ status: VideoPlayerStatus; error?: string }>(() => ({ status: player.status }));
  const [aspect, setAspect] = useState<number | null>(() => {
    const frame = readyThumb(uri);
    return frame?.width && frame.height ? frame.width / frame.height : null;
  });
  const knownAspect = useRef(aspect !== null);
  useEffect(() => {
    let alive = true;
    let asked = knownAspect.current;
    const apply = (next: { status: VideoPlayerStatus; error?: string }) => {
      setStatus(next);
      if (next.status !== 'readyToPlay' || asked) return;
      asked = true;
      void readAspect(player, () => alive).then((value) => { if (alive) setAspect(value); });
    };
    apply({ status: player.status });
    const sub = player.addListener('statusChange', (e) => apply({ status: e.status, error: e.error?.message }));
    const voice = useVoiceAudioState.subscribe((state, previous) => {
      if (state.voiceActive && !previous.voiceActive) player.pause();
    });
    return () => { alive = false; sub.remove(); voice(); };
  }, [player]);
  // Só tocando: no iPhone, mudar a velocidade de um vídeo parado o põe para tocar.
  useEffect(() => {
    const apply = (playing: boolean) => { if (playing && player.playbackRate !== rate) player.playbackRate = rate; };
    apply(player.playing);
    const sub = player.addListener('playingChange', (e) => apply(e.isPlaying));
    return () => sub.remove();
  }, [player, rate]);
  // Fora do palco, que a tela cheia remonta.
  const playback = usePlayback(player);

  const { full, toggle } = useFullscreen(aspect !== null && aspect > 1);
  const stage = (
    <VideoStage player={player} playback={playback} status={status} title={title} rate={rate} onRate={onRate} actions={actions} aspect={aspect}
      full={full} onFull={toggle} />
  );
  // Uma vista por vez: no Android o player só desenha na última que o recebeu.
  if (!full) return stage;
  return (
    <View style={styles.page}>
      <RootLayer onClose={toggle}>{stage}</RootLayer>
    </View>
  );
}

/** Tela cheia que deita o celular no vídeo largo. A tela só volta a mostrar o visor depois de ficar em pé de novo. */
function useFullscreen(wide: boolean) {
  const [full, setFull] = useState(false);
  useEffect(() => {
    if (!full) return;
    const bars = SystemBars.pushStackEntry({ hidden: true });
    // Tirar a entrada sozinho não traz as barras de volta: nenhuma outra tela diz o estado delas.
    return () => { SystemBars.popStackEntry(bars); SystemBars.setHidden(false); };
  }, [full]);
  const alive = useRef(true);
  const busy = useRef(false);
  useEffect(() => {
    alive.current = true;
    // Fechar o visor com o vídeo deitado também devolve a tela.
    return () => {
      alive.current = false;
      unlockLandscape().catch(reportLockFailure);
    };
  }, []);
  // A proporção pode chegar com a tela cheia já aberta.
  useEffect(() => { if (full && wide) lockLandscape().catch(reportLockFailure); }, [full, wide]);
  const change = async (next: boolean) => {
    if (busy.current) return;
    busy.current = true;
    try {
      if (!next) await unlockLandscape();
      else if (wide) await lockLandscape();
    } catch (e) {
      // Sem conseguir virar, a tela cheia abre em pé mesmo.
      reportLockFailure(e);
    } finally {
      busy.current = false;
      if (alive.current) setFull(next);
    }
  };
  return { full, toggle: () => { void change(!full); } };
}

/** Com leitor de tela os controles não somem: quem não os vê não teria como trazê-los de volta. */
function useScreenReader() {
  const [on, setOn] = useState(false);
  useEffect(() => {
    let alive = true;
    AccessibilityInfo.isScreenReaderEnabled().then((v) => { if (alive) setOn(v); }, () => {});
    const sub = AccessibilityInfo.addEventListener('screenReaderChanged', setOn);
    return () => { alive = false; sub.remove(); };
  }, []);
  return on;
}

type Playback = ReturnType<typeof usePlayback>;

function usePlayback(player: VideoPlayer) {
  const [playing, setPlaying] = useState(() => player.playing);
  const [muted, setMuted] = useState(() => player.muted);
  const [ended, setEnded] = useState(false);
  // Ponto pedido, até o player chegar nele.
  const [sought, setSought] = useState<number | null>(null);
  // O próximo toque pode vir antes de redesenhar.
  const target = useRef<number | null>(null);
  useEffect(() => {
    const arrived = () => { target.current = null; setSought(null); };
    const subs = [
      player.addListener('playingChange', (e) => { setPlaying(e.isPlaying); if (e.isPlaying) setEnded(false); }),
      player.addListener('mutedChange', (e) => setMuted(e.muted)),
      player.addListener('timeUpdate', arrived),
      player.addListener('playToEnd', () => { setEnded(true); arrived(); }),
    ];
    return () => { for (const s of subs) s.remove(); };
  }, [player]);
  const seek = (to: number) => {
    const position = Math.min(player.duration || 0, Math.max(0, to));
    player.currentTime = position;
    setEnded(false);
    target.current = position;
    setSought(position);
  };
  const skip = (side: 1 | -1) => seek((target.current ?? player.currentTime) + side * SKIP_S);
  const toggle = () => {
    if (player.playing) { player.pause(); return; }
    if (ended) player.replay();
    player.play();
  };
  const toggleMute = () => { player.muted = !player.muted; };
  return { playing, muted, ended, sought, seek, skip, toggle, toggleMute };
}

function VideoStage({ player, playback, status, title, rate, onRate, actions, aspect, full, onFull }: {
  player: VideoPlayer; playback: Playback; status: { status: VideoPlayerStatus; error?: string }; title: string; rate: number; onRate: (rate: number) => void;
  actions: LightboxAction[]; aspect: number | null; full: boolean; onFull: () => void;
}) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const reader = useScreenReader();
  const { playing, muted, ended } = playback;
  const [shown, setShown] = useState(true);
  const [menu, setMenu] = useState(false);
  const [dragging, setDragging] = useState(false);
  // Cada toque num controle recomeça a contagem para eles sumirem.
  const [touches, setTouches] = useState(0);
  const touched = () => setTouches((n) => n + 1);
  const [skipped, setSkipped] = useState<{ side: 1 | -1; n: number } | null>(null);
  const width = useRef(0);
  // Ampliar é para ver o vídeo: os controles saem da frente, e o toque os traz de volta.
  const zoom = useVideoZoom(aspect, () => { setMenu(false); setShown(false); });

  const visible = shown || reader;
  const canHide = visible && playing && !menu && !dragging && !reader && !actions.some((a) => a.slot);
  useEffect(() => {
    if (!canHide) return;
    const timer = setTimeout(() => setShown(false), HIDE_MS);
    return () => clearTimeout(timer);
  }, [canHide, touches]);
  useEffect(() => {
    if (!skipped) return;
    const timer = setTimeout(() => setSkipped(null), 600);
    return () => clearTimeout(timer);
  }, [skipped]);

  const skip = (side: 1 | -1) => { playback.skip(side); touched(); };
  const onTap = () => {
    if (menu) { setMenu(false); return; }
    setShown((v) => !v);
  };
  const onDoubleTap = (x: number) => {
    const side = x < width.current / 2 ? -1 : 1;
    haptic.selection();
    skip(side);
    setSkipped((s) => ({ side, n: s?.side === side ? s.n + 1 : 1 }));
  };
  const double = Gesture.Tap().numberOfTaps(2).maxDistance(24).maxDelay(DOUBLE_TAP_MS)
    .onEnd((e, success) => { if (success) scheduleOnRN(onDoubleTap, e.x); });
  const single = Gesture.Tap().maxDistance(10).onEnd((_e, success) => { if (success) scheduleOnRN(onTap); });

  const failed = status.status === 'error';
  const loading = status.status === 'loading';
  const centered = visible && !failed && !menu;
  const spinner = <ActivityIndicator color={theme.ink.onAccent} accessibilityLabel={m.comum_carregando()} />;
  const playLabel = playing ? m.native_video_pause() : m.native_video_play();
  const fullLabel = full ? m.native_video_exit_fullscreen() : m.native_video_fullscreen();
  const pad = full ? {
    paddingLeft: Math.max(insets.left, theme.base.space[4]), paddingRight: Math.max(insets.right, theme.base.space[4]),
  } : null;

  return (
    <View style={[styles.page, !full && styles.centered]}>
      <View style={full || !aspect ? styles.page : [styles.frame, { aspectRatio: aspect }]} onLayout={(e) => { const { width: w, height: h } = e.nativeEvent.layout; width.current = w; zoom.layout(w, h); }}>
        <Animated.View style={[StyleSheet.absoluteFill, zoom.style]}>
          <VideoView player={player} style={StyleSheet.absoluteFill} nativeControls={false} contentFit="contain"
            onFirstFrameRender={() => keepScreenOn(player)} />
        </Animated.View>
        <GestureDetector gesture={Gesture.Race(zoom.gesture, Gesture.Exclusive(double, single))}>
          <View style={StyleSheet.absoluteFill} testID="video-touch" />
        </GestureDetector>
        {skipped ? (
          <View style={[styles.skipped, skipped.side < 0 ? styles.skippedLeft : styles.skippedRight]} pointerEvents="none">
            <Text style={styles.skippedText}>{`${skipped.side < 0 ? '−' : '+'}${SKIP_S * skipped.n} s`}</Text>
          </View>
        ) : null}
        {failed ? (
          <View style={styles.overlay} pointerEvents="none">
            <Text style={styles.message} accessibilityRole="alert">
              {status.error ? `${m.visor_nao_carregou()}\n${status.error}` : m.visor_nao_carregou()}
            </Text>
          </View>
        ) : null}
        {visible && !failed ? <View style={[StyleSheet.absoluteFill, styles.shade]} pointerEvents="none" /> : null}
        {loading && !centered ? <View style={styles.overlay} pointerEvents="none">{spinner}</View> : null}
        {/* Cada pulo carrega por um instante: os botões ficam, para o próximo toque não cair no vídeo. */}
        {centered ? (
          <View style={[styles.overlay, styles.center]} pointerEvents="box-none">
            <SkipButton side={-1} onPress={() => skip(-1)} />
            {loading ? <View style={styles.play}>{spinner}</View> : (
              <Pressable onPress={() => { playback.toggle(); touched(); }} style={styles.play} accessibilityRole="button" accessibilityLabel={playLabel}>
                <Icon name={playing ? 'Pause' : ended ? 'RotateCcw' : 'Play'} size={28} color={theme.ink.onAccent} />
              </Pressable>
            )}
            <SkipButton side={1} onPress={() => skip(1)} />
          </View>
        ) : null}
        {/* Na tela cheia o topo fica até no erro: é a saída. */}
        {full && (visible || failed) ? (
          <View style={[styles.top, pad, { paddingTop: Math.max(insets.top, theme.base.space[2]) }]} pointerEvents="box-none">
            <ControlButton icon="ArrowLeft" label={m.native_video_exit_fullscreen()} onPress={onFull} />
            <Text style={styles.title} numberOfLines={1}>{title}</Text>
            {actions.map((a) => a.slot
              ? <View key={a.icon} style={styles.button}>{a.slot}</View>
              : <ControlButton key={a.icon} icon={a.icon} label={a.a11y} onPress={a.onPress} />)}
          </View>
        ) : null}
        {visible && !failed ? (
          <View style={[styles.bottom, pad, full && { paddingBottom: Math.max(insets.bottom, theme.base.space[2]) }]} pointerEvents="box-none">
            {menu ? <RateMenu rate={rate} onPick={(r) => { haptic.selection(); onRate(r); setMenu(false); }} /> : null}
            <VideoTimeline player={player} sought={playback.sought} onDrag={setDragging} onSeek={playback.seek}>
              <Pressable onPress={() => setMenu((v) => !v)} style={styles.rateHit} accessibilityRole="button"
                accessibilityLabel={m.native_video_speed({ rate: rateLabel(rate) })} accessibilityState={{ expanded: menu }}>
                <RatePill rate={rate} on={rate !== 1} />
              </Pressable>
              <ControlButton icon={muted ? 'VolumeX' : 'Volume2'} label={muted ? m.native_video_unmute() : m.native_video_mute()}
                onPress={() => { playback.toggleMute(); touched(); }} />
              <ControlButton icon={full ? 'Minimize' : 'Maximize'} label={fullLabel} onPress={onFull} />
            </VideoTimeline>
          </View>
        ) : null}
      </View>
    </View>
  );
}

/** A barra, o relógio e os botões ao lado dele. Só esta parte redesenha a cada aviso de tempo, e só com os controles à vista. */
function VideoTimeline({ player, sought, onDrag, onSeek, children }: {
  player: VideoPlayer; sought: number | null; onDrag: (dragging: boolean) => void; onSeek: (to: number) => void; children: ReactNode;
}) {
  const [time, setTime] = useState(() => readTime(player));
  const [scrub, setScrub] = useState<number | null>(null);
  useEffect(() => {
    const read = () => setTime(readTime(player));
    const subs = [player.addListener('timeUpdate', read), player.addListener('sourceLoad', read), player.addListener('playToEnd', read)];
    return () => { for (const s of subs) s.remove(); };
  }, [player]);
  const position = scrub ?? sought ?? time.position;
  return (
    <>
      <SeekBar position={position} buffered={time.buffered} duration={time.duration}
        onScrub={(to) => { setScrub(to); onDrag(to !== null); }}
        onSeek={(to) => { setScrub(null); onDrag(false); onSeek(to); }} />
      <View style={styles.row}>
        <Text style={styles.time} numberOfLines={1}>{`${videoClock(position)} / ${videoClock(time.duration)}`}</Text>
        {children}
      </View>
    </>
  );
}

function readTime(player: VideoPlayer) {
  return { position: player.currentTime, buffered: player.bufferedPosition, duration: Number.isFinite(player.duration) ? player.duration : 0 };
}

function ControlButton({ icon, label, onPress }: { icon: IconName; label: string; onPress: () => void }) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} style={styles.button} accessibilityRole="button" accessibilityLabel={label}>
      <Icon name={icon} size={20} color={theme.ink.onAccent} />
    </Pressable>
  );
}

function SkipButton({ side, onPress }: { side: 1 | -1; onPress: () => void }) {
  const { theme } = useUnistyles();
  const paths = side < 0 ? ['M12 5a7.5 7.5 0 11-7.3 5.8', 'M12 1.8L8.6 5 12 8.2'] : ['M12 5a7.5 7.5 0 107.3 5.8', 'M12 1.8L15.4 5 12 8.2'];
  return (
    <Pressable onPress={onPress} style={styles.skip} accessibilityRole="button"
      accessibilityLabel={side < 0 ? m.native_video_back() : m.native_video_forward()}>
      <Svg width={34} height={34} viewBox="0 0 24 24">
        {paths.map((d) => <Path key={d} d={d} fill="none" stroke={theme.ink.onAccent} strokeWidth={1.6} strokeLinecap="round" strokeLinejoin="round" />)}
      </Svg>
      <Text style={styles.skipText} allowFontScaling={false}>{SKIP_S}</Text>
    </Pressable>
  );
}

function RatePill({ rate, on }: { rate: number; on: boolean }): ReactNode {
  return <View style={[styles.pill, on && styles.pillOn]}><Text style={styles.pillText}>{rateLabel(rate)}</Text></View>;
}

function RateMenu({ rate, onPick }: { rate: number; onPick: (rate: number) => void }) {
  return (
    <View style={styles.menu} accessibilityRole="radiogroup">
      {RATES.map((r) => (
        <Pressable key={r} onPress={() => onPick(r)} style={styles.menuItem} accessibilityRole="radio"
          accessibilityState={{ checked: r === rate }} accessibilityLabel={rateLabel(r)}>
          <RatePill rate={r} on={r === rate} />
        </Pressable>
      ))}
    </View>
  );
}

/** Arrastar mostra o tempo do ponto; o vídeo só pula ao soltar, porque cada pulo é um pedido ao servidor. */
function SeekBar({ position, buffered, duration, onScrub, onSeek }: {
  position: number; buffered: number; duration: number; onScrub: (to: number | null) => void; onSeek: (to: number) => void;
}) {
  const width = useRef(0);
  const start = useRef({ x: 0, page: 0 });
  const at = (e: GestureResponderEvent) => barPosition(start.current.x + e.nativeEvent.pageX - start.current.page, width.current, duration);
  const part = (value: number) => `${duration > 0 ? Math.min(100, Math.max(0, (value / duration) * 100)) : 0}%` as const;
  const step = (e: AccessibilityActionEvent) => {
    const side = e.nativeEvent.actionName === 'increment' ? 1 : -1;
    onSeek(position + side * SKIP_S);
  };
  return (
    <View
      style={styles.bar}
      testID="video-seek"
      onLayout={(e) => { width.current = e.nativeEvent.layout.width; }}
      onStartShouldSetResponder={() => duration > 0}
      onResponderTerminationRequest={() => false}
      onResponderGrant={(e) => { start.current = { x: e.nativeEvent.locationX, page: e.nativeEvent.pageX }; onScrub(at(e)); }}
      onResponderMove={(e) => onScrub(at(e))}
      onResponderRelease={(e) => onSeek(at(e))}
      onResponderTerminate={() => onScrub(null)}
      accessible
      accessibilityRole="adjustable"
      accessibilityLabel={m.native_video_seek()}
      accessibilityValue={{ text: `${videoClock(position)} / ${videoClock(duration)}` }}
      accessibilityActions={[{ name: 'increment' }, { name: 'decrement' }]}
      onAccessibilityAction={step}
    >
      <View style={styles.track} pointerEvents="none">
        <View style={[styles.fill, styles.fillBuffered, { width: part(buffered) }]} />
        <View style={[styles.fill, styles.fillPlayed, { width: part(position) }]} />
        <View style={[styles.knob, { left: part(position) }]} />
      </View>
    </View>
  );
}

// Sem fundo, no Android o toque vaza para o vídeo.
const TOUCHABLE = 'rgba(0,0,0,0.01)';

const styles = StyleSheet.create((theme) => ({
  page: { flex: 1, backgroundColor: '#000' },
  centered: { justifyContent: 'center' },
  // O mínimo cabe os controles num vídeo muito largo; o vídeo em pé para na altura da tela e fica com sobra dos lados.
  frame: { overflow: 'hidden', alignSelf: 'center', width: '100%', maxHeight: '100%', minHeight: 180 },
  overlay: { ...StyleSheet.absoluteFillObject, alignItems: 'center', justifyContent: 'center', padding: theme.base.space[4] },
  shade: { backgroundColor: 'rgba(0,0,0,0.35)' },
  message: { color: theme.ink.onAccent, textAlign: 'center', fontSize: theme.base.text.sm },
  center: { flexDirection: 'row', gap: theme.base.space[5] },
  play: {
    width: 60, height: 60, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center', backgroundColor: 'rgba(0,0,0,0.5)',
  },
  skip: { width: 48, height: 48, alignItems: 'center', justifyContent: 'center', backgroundColor: TOUCHABLE },
  skipText: { position: 'absolute', color: theme.ink.onAccent, fontSize: theme.base.text.xxxs, lineHeight: 13, top: 19, fontWeight: theme.base.weight.bold },
  skipped: {
    position: 'absolute', top: 0, bottom: 0, width: '35%', alignItems: 'center', justifyContent: 'center', backgroundColor: 'rgba(255,255,255,0.12)',
  },
  skippedLeft: { left: 0 },
  skippedRight: { right: 0 },
  skippedText: { color: theme.ink.onAccent, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] },
  top: { position: 'absolute', top: 0, left: 0, right: 0, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  title: { flex: 1, color: theme.ink.onAccent, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  bottom: { position: 'absolute', left: 0, right: 0, bottom: 0, paddingHorizontal: theme.base.space[2] },
  row: { flexDirection: 'row', alignItems: 'center' },
  time: { flex: 1, color: theme.ink.onAccent, fontSize: theme.base.text.xxs, fontFamily: theme.type.mono.fontFamily },
  button: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center', backgroundColor: TOUCHABLE },
  rateHit: { minWidth: 48, height: 44, alignItems: 'center', justifyContent: 'center', backgroundColor: TOUCHABLE },
  pill: {
    borderRadius: theme.base.radius.full, borderWidth: 1, borderColor: 'rgba(255,255,255,0.45)', paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[0.5],
  },
  pillOn: { backgroundColor: theme.tokens.accent.base, borderColor: theme.tokens.accent.base },
  pillText: { color: theme.ink.onAccent, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold, fontFamily: theme.type.mono.fontFamily },

  menu: {
    alignSelf: 'flex-end', maxWidth: '100%', flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'center', borderRadius: theme.base.radius.md,
    backgroundColor: 'rgba(20,22,27,0.95)', paddingHorizontal: theme.base.space[1],
  },
  menuItem: { minWidth: 48, height: 44, alignItems: 'center', justifyContent: 'center' },
  bar: { height: 28, justifyContent: 'center', backgroundColor: TOUCHABLE },
  track: { height: 4, borderRadius: theme.base.radius.full, backgroundColor: 'rgba(255,255,255,0.28)' },
  fill: { position: 'absolute', left: 0, top: 0, bottom: 0, borderRadius: theme.base.radius.full },
  fillBuffered: { backgroundColor: 'rgba(255,255,255,0.5)' },
  fillPlayed: { backgroundColor: theme.tokens.accent.base },
  knob: { position: 'absolute', top: -5, width: 14, height: 14, marginLeft: -7, borderRadius: theme.base.radius.full, backgroundColor: theme.ink.onAccent },
}));
