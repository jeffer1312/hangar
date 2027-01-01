import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { Text, View } from 'react-native';
import { Gesture, GestureDetector } from 'react-native-gesture-handler';
import Animated, { useAnimatedStyle, useSharedValue, type SharedValue } from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import Svg, { Defs, LinearGradient, Rect, Stop } from 'react-native-svg';
import { StyleSheet } from 'react-native-unistyles';
import { haptic } from '../../ui/haptics';
import { usePalette } from './AssistantPageParts';
import { hexToHsv, hsvToHex, type Hsv } from './hsv';
import * as m from '@hangar/core/src/paraglide/messages';

const THUMB = 26;
/** Um passo pelo leitor de tela. */
const STEP = 0.05;
const HUES = Array.from({ length: 7 }, (_, i) => hsvToHex((i / 6) % 1, 1, 1));

/** Cor livre em três faixas que só andam na horizontal: na vertical o dedo continua rolando a folha. A cor sai ao soltar. */
export function ColorPicker({ value, onChange }: { value: string; onChange: (hex: string) => void }) {
  const p = usePalette();
  const [hsv, setHsv] = useState<Hsv>(() => hexToHsv(value));
  const hue = useSharedValue(hsv[0]);
  const saturation = useSharedValue(hsv[1]);
  const light = useSharedValue(hsv[2]);
  const show = (next: Hsv) => { setHsv(next); [hue.value, saturation.value, light.value] = next; };
  // Cor que veio de fora (uma pronta, outro aparelho). A que saiu daqui já é esta: reler perderia o matiz do cinza e do preto.
  useEffect(() => { if (hsvToHex(...hsv) !== value) show(hexToHsv(value)); }, [value]);
  const set = (channel: number, to: number) => {
    const next = hsv.map((x, i) => (i === channel ? to : x)) as unknown as Hsv;
    show(next);
    haptic.selection();
    onChange(hsvToHex(...next));
  };
  const sample = useAnimatedStyle(() => ({ backgroundColor: hsvToHex(hue.value, saturation.value, light.value) }));
  const [h, s, v] = hsv;
  return <View style={styles.picker}>
    <Animated.View style={[styles.sample, { borderColor: p.line2 }, sample]} />
    <Track label={m.assistant_look_color_hue()} live={hue} at={h} stops={HUES} onDone={(to) => set(0, to)} />
    <Track label={m.assistant_look_color_saturation()} live={saturation} at={s} stops={[hsvToHex(h, 0, v), hsvToHex(h, 1, v)]} onDone={(to) => set(1, to)} />
    <Track label={m.assistant_look_color_brightness()} live={light} at={v} stops={['#000000', hsvToHex(h, s, 1)]} onDone={(to) => set(2, to)} />
  </View>;
}

function Track({ label, live, at, stops, onDone }: { label: string; live: SharedValue<number>; at: number; stops: readonly string[]; onDone: (to: number) => void }) {
  const p = usePalette();
  const id = useId().replace(/[^a-zA-Z0-9]/g, '');
  const width = useSharedValue(0);
  // O gesto não se refaz quando a folha redesenha no meio do arraste.
  const done = useRef(onDone);
  done.current = onDone;
  const release = useCallback((to: number) => done.current(to), []);
  const gesture = useMemo(() => {
    const follow = (x: number) => {
      'worklet';
      if (width.value > THUMB) live.value = Math.max(0, Math.min(1, (x - THUMB / 2) / (width.value - THUMB)));
    };
    return Gesture.Race(
      Gesture.Pan().activeOffsetX([-4, 4]).failOffsetY([-12, 12])
        .onUpdate((e) => { 'worklet'; follow(e.x); })
        .onEnd(() => { 'worklet'; scheduleOnRN(release, live.value); }),
      Gesture.Tap().onEnd((e, success) => {
        'worklet';
        if (!success) return;
        follow(e.x);
        scheduleOnRN(release, live.value);
      }),
    );
  }, [width, live, release]);
  const thumb = useAnimatedStyle(() => ({ transform: [{ translateX: live.value * Math.max(0, width.value - THUMB) }] }));
  return <View style={styles.track}>
    <Text style={[styles.label, { color: p.sub }]} accessible={false} importantForAccessibility="no">{label}</Text>
    <GestureDetector gesture={gesture}>
      <View collapsable={false} style={styles.touch} onLayout={(e) => { width.value = e.nativeEvent.layout.width; }}
        accessible accessibilityRole="adjustable" accessibilityLabel={label} accessibilityValue={{ min: 0, max: 100, now: Math.round(at * 100) }}
        accessibilityActions={[{ name: 'increment' }, { name: 'decrement' }]}
        onAccessibilityAction={(e) => onDone(Math.max(0, Math.min(1, at + (e.nativeEvent.actionName === 'increment' ? STEP : -STEP))))}>
        <View style={[styles.bar, { borderColor: p.line2 }]}>
          <Svg width="100%" height="100%">
            <Defs><LinearGradient id={id} x1="0" y1="0" x2="1" y2="0">{stops.map((color, i) => <Stop key={i} offset={i / (stops.length - 1)} stopColor={color} />)}</LinearGradient></Defs>
            <Rect x="0" y="0" width="100%" height="100%" fill={`url(#${id})`} />
          </Svg>
        </View>
        <Animated.View pointerEvents="none" style={[styles.thumb, thumb]} />
      </View>
    </GestureDetector>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  picker: { gap: theme.base.space[1], paddingTop: theme.base.space[2] },
  sample: { height: 32, borderRadius: theme.base.radius.sm, borderWidth: 1 },
  track: { gap: 0 },
  label: { fontSize: theme.base.text.xs, paddingTop: theme.base.space[1] },
  touch: { height: 44, justifyContent: 'center' },
  bar: { height: 20, borderRadius: theme.base.radius.full, borderWidth: 1, overflow: 'hidden' },
  thumb: { position: 'absolute', left: 0, width: THUMB, height: THUMB, borderRadius: THUMB / 2, borderWidth: 3, borderColor: '#ffffff', backgroundColor: 'rgba(0,0,0,0.25)',
    shadowColor: '#000', shadowOpacity: 0.3, shadowRadius: 3, shadowOffset: { width: 0, height: 1 }, elevation: 3 },
}));
