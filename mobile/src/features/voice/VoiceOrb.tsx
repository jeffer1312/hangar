import { memo, useContext, useEffect, useId, useMemo, useState } from 'react';
import { View } from 'react-native';
import Animated, { Easing, useAnimatedProps, useAnimatedStyle, useFrameCallback, useReducedMotion, useSharedValue, withDelay, withTiming, type SharedValue } from 'react-native-reanimated';
import Svg, { Circle, Defs, Path, RadialGradient, Stop } from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { LiveVoiceSpeaker } from '@hangar/core';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { misturar } from '../../theme/paleta';
import { blendDots, MOVING_FORMS, ORB_BOX, ORB_R, orbColors, orbSkin, VOICE_ORB_TONES, voiceOrbDots, voiceOrbPaths, type VoiceOrbForm, type VoiceOrbSkin } from './voiceOrbFrame';
import type { LiveVoiceLevels } from './LiveVoiceSheet';

/** Raio da orbe acima do campo. */
export const DOCK_ORB = 40;
const AnimatedPath = Animated.createAnimatedComponent(Path);
// Cada quadro refaz a geometria do SVG: 30 por segundo acompanham a voz sem pedir a taxa da tela.
const FRAME_MS = 33;
const MORPH_S = 0.38;
/** O tempo da troca, com folga para o último quadro; o "!" ainda treme depois dela. */
const SETTLE_MS = 480;
const WARN_SETTLE_MS = 700;
/** Pausa entre sílabas não é fim de fala. */
const HOLD_MS = 600;
const RING_DELAY_MS = 100;
const RING_MS = 600;
// Instante em que a esfera parada mostra os três arcos em volume.
const STILL_S = 0.6;
const STILL_LEVEL = 0.5;
const morph = Easing.bezierFn(0.77, 0, 0.175, 1);
const out = Easing.bezierFn(0.23, 1, 0.32, 1);
const still = (form: VoiceOrbForm) => voiceOrbDots(form, STILL_S, 99, STILL_LEVEL);

function Tone({ index, paths, fill, opacity }: { index: number; paths: SharedValue<string[]>; fill: string; opacity: number }) {
  const props = useAnimatedProps(() => ({ d: paths.value[index] }));
  return <AnimatedPath animatedProps={props} fill={fill} fillOpacity={opacity} />;
}

/** O desenho numa cor. Na troca de estado as duas cores ficam juntas, uma saindo e a outra entrando. */
function Layer({ skin, dark, accent, size, paths, shown, fade, fixed }: {
  skin: VoiceOrbSkin; dark: boolean; accent?: string; size: number; paths: SharedValue<string[]>; shown: SharedValue<VoiceOrbSkin>; fade: SharedValue<number>;
  /** Sem relógio: o desenho pronto, sem nada para a thread de UI acompanhar. */
  fixed: string[] | null;
}) {
  const id = useId().replace(/[^a-zA-Z0-9]/g, '');
  const { low, high, glow } = orbColors(skin, dark, accent);
  const fills = useMemo(() => VOICE_ORB_TONES.map(([light]) => misturar(low, high, light)), [low, high]);
  const style = useAnimatedStyle(() => ({ opacity: shown.value === skin ? fade.value : 1 - fade.value }));
  const drawing = <Svg width={size} height={size} viewBox={`${-ORB_BOX} ${-ORB_BOX} ${ORB_BOX * 2} ${ORB_BOX * 2}`}>
    <Defs>
      <RadialGradient id={id} cx={0} cy={0} r={ORB_BOX} gradientUnits="userSpaceOnUse">
        <Stop offset={0} stopColor={low} stopOpacity={glow} />
        <Stop offset={0.55} stopColor={low} stopOpacity={glow * 0.4} />
        <Stop offset={1} stopColor={low} stopOpacity={0} />
      </RadialGradient>
    </Defs>
    <Circle cx={0} cy={0} r={ORB_BOX} fill={`url(#${id})`} />
    {VOICE_ORB_TONES.map(([, opacity], i) => fixed
      ? <Path key={i} d={fixed[i]} fill={fills[i]} fillOpacity={opacity} />
      : <Tone key={i} index={i} paths={paths} fill={fills[i]} opacity={opacity} />)}
  </Svg>;
  return fixed ? <View style={styles.layer}>{drawing}</View> : <Animated.View style={[styles.layer, style]}>{drawing}</Animated.View>;
}

/** O anel que se abre quando o visto aparece. */
function Ring({ radius, color }: { radius: number; color: string }) {
  const u = useSharedValue(0);
  useEffect(() => { u.value = withDelay(RING_DELAY_MS, withTiming(1, { duration: RING_MS, easing: Easing.linear })); }, [u]);
  const style = useAnimatedStyle(() => ({
    opacity: u.value > 0 ? (1 - u.value) * 0.8 : 0,
    transform: [{ scale: (0.85 + 0.4 * out(u.value)) / 1.25 }],
  }));
  const side = radius * 2.5;
  return <Animated.View style={[styles.ring, { width: side, height: side, left: radius - side / 2, top: radius - side / 2, borderRadius: side / 2, borderColor: color }, style]} />;
}

/** Quem fala, sem soltar na pausa entre duas sílabas. */
export function useHeldSpeaker(speaker: LiveVoiceSpeaker): LiveVoiceSpeaker {
  const [held, setHeld] = useState(speaker);
  if (speaker !== 'idle' && speaker !== held) setHeld(speaker);
  useEffect(() => {
    if (speaker !== 'idle' || held === 'idle') return;
    const timer = setTimeout(() => setHeld('idle'), HOLD_MS);
    return () => clearTimeout(timer);
  }, [speaker, held]);
  return speaker === 'idle' ? held : speaker;
}

/** O volume de quem a forma acompanha, direto para a thread de UI. */
export function useOrbLevel(levels: LiveVoiceLevels, form: VoiceOrbForm): SharedValue<number> {
  const level = useSharedValue(0);
  const side = form === 'speak' ? 'output' : form === 'listen' ? 'input' : null;
  useEffect(() => {
    if (!side) return;
    const read = () => { level.value = levels.get()[side]; };
    read();
    return levels.subscribe(read);
  }, [levels, side, level]);
  return level;
}

/** A orbe da voz, com `radius` de raio; o brilho passa dele e não ocupa lugar. Parada, silenciada e nos avisos não pede quadro
 *  nenhum; com movimento reduzido ela só troca de desenho. `accent`: a cor do repouso. */
export const VoiceOrb = memo(function VoiceOrb({ form, radius, level, accent }: { form: VoiceOrbForm; radius: number; level?: SharedValue<number>; accent?: string }) {
  const { rt } = useUnistyles();
  const dark = rt.themeName !== 'light';
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const skin = orbSkin(form);
  const fixed = useMemo(() => (reduced ? voiceOrbPaths(still(form)) : null), [reduced, form]);
  // A forma que já assentou: até a nova chegar lá, as duas cores ficam montadas.
  const [settled, setSettled] = useState(form);
  const running = !reduced && !paused && (MOVING_FORMS.has(form) || settled !== form);

  const silence = useSharedValue(0);
  const heard = level ?? silence;
  const smooth = useSharedValue(0);
  const dots = useSharedValue<number[]>([]);
  const from = useSharedValue<number[]>([]);
  const paths = useSharedValue<string[]>(useMemo(() => voiceOrbPaths(still(form)), []));
  const shown = useSharedValue<VoiceOrbForm>(form);
  const shownSkin = useSharedValue<VoiceOrbSkin>(skin);
  const fade = useSharedValue(1);
  const clock = useSharedValue(STILL_S);
  const last = useSharedValue(0);
  const switchedAt = useSharedValue(-99);

  const frame = useFrameCallback(({ timestamp }) => {
    const step = timestamp - last.value;
    if (step < FRAME_MS) return;
    last.value = timestamp;
    clock.value += Math.min(step, 2 * FRAME_MS) / 1000;
    if (shown.value !== form) {
      from.value = dots.value.length ? dots.value : voiceOrbDots(shown.value, clock.value, 99, smooth.value);
      shown.value = form;
      shownSkin.value = skin;
      switchedAt.value = clock.value;
    }
    smooth.value += (heard.value - smooth.value) * 0.45;
    const since = clock.value - switchedAt.value;
    const k = from.value.length ? morph(Math.min(1, since / MORPH_S)) : 1;
    const next = voiceOrbDots(form, clock.value, since, smooth.value);
    dots.value = k < 1 ? blendDots(from.value, next, k) : next;
    if (k >= 1) from.value = [];
    fade.value = k;
    paths.value = voiceOrbPaths(dots.value);
  }, false);

  useEffect(() => {
    frame.setActive(running);
    return () => frame.setActive(false);
  }, [frame, running]);

  useEffect(() => {
    if (settled === form) return;
    const timer = setTimeout(() => setSettled(form), form === 'warn' ? WARN_SETTLE_MS : SETTLE_MS);
    return () => clearTimeout(timer);
  }, [settled, form]);

  // Parada com o relógio desligado: o desenho final entra inteiro, mesmo que a troca não tenha rodado (tela coberta).
  useEffect(() => {
    if (reduced || running) return;
    const dotsNow = still(form);
    dots.value = dotsNow;
    from.value = [];
    shown.value = form;
    shownSkin.value = skin;
    fade.value = 1;
    paths.value = voiceOrbPaths(dotsNow);
  }, [reduced, running, form, skin]);

  const size = (radius * 2 * ORB_BOX) / ORB_R;
  const leaving = orbSkin(settled);
  const layer = (which: VoiceOrbSkin) => <Layer key={which} skin={which} dark={dark} accent={accent} size={size} paths={paths} shown={shownSkin} fade={fade} fixed={fixed} />;
  return (
    <View testID={`voice-orb-${form}`} style={{ width: radius * 2, height: radius * 2 }} pointerEvents="none"
      accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <View style={{ position: 'absolute', left: radius - size / 2, top: radius - size / 2, width: size, height: size }}>
        {!reduced && leaving !== skin ? layer(leaving) : null}
        {layer(skin)}
      </View>
      {form === 'ok' && !reduced && !paused ? <Ring radius={radius} color={orbColors('ok', dark).low} /> : null}
    </View>
  );
});

const styles = StyleSheet.create(() => ({
  layer: { position: 'absolute', left: 0, top: 0 },
  ring: { position: 'absolute', borderWidth: 2.4 },
}));
