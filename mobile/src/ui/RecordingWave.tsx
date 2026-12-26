import { memo, useEffect, useMemo, useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { MenuView } from '@react-native-menu/menu';
import Animated, { useAnimatedStyle, useFrameCallback, useReducedMotion, useSharedValue, withTiming, type SharedValue } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { DICTATION_EXTRA_MINUTES, DICTATION_MAX_MINUTES, dictationLimitOptions, formatCountdown } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { withAlpha } from '../features/config/colors';
import type { DictationLimit } from '../features/ditado/useDitado';
import { Icon } from './Icon';
import { menuOption } from './menuOption';

const BAR = 3;
const GAP = 2;
const MIN = 6;
const HEIGHT = 40;

function Bar({ index, levels, reduced, color }: { index: number; levels: SharedValue<number[]>; reduced: boolean; color: string }) {
  const style = useAnimatedStyle(() => {
    const level = levels.value[index];
    // Posição ainda sem amostra fica vazia: a onda cresce da esquerda, como no PC.
    const height = level === undefined ? 0 : MIN + Math.min(1, Math.max(0, level)) * (HEIGHT - MIN);
    return { height: reduced ? height : withTiming(height, { duration: 90 }) };
  });
  return <Animated.View style={[styles.bar, { backgroundColor: color }, style]} />;
}

// "/ 10:00": o máximo desta gravação, que abre o menu para trocá-lo ali mesmo.
function LimitMenu({ limit, seconds, color }: { limit: DictationLimit; seconds: number; color: string }) {
  const minutes = limit.ceilingMs / 60_000;
  // Lista nova a cada segundo fecharia o menu nativo aberto: ela só muda quando um tempo deixa de caber.
  const fitting = dictationLimitOptions(seconds * 1000).join();
  // Aberto, ele fica com a lista que mostrou: o Android acha a opção tocada pela posição na lista atual.
  const [open, setOpen] = useState(false);
  const shown = useRef(fitting);
  if (!open) shown.current = fitting;
  const offered = shown.current;
  const actions = useMemo(() => offered.split(',').filter(Boolean).map((n) =>
    menuOption(n, m.status_duration_minutes({ n }), Number(n) === minutes)), [offered, minutes]);
  const max = formatCountdown(limit.ceilingMs / 1000);
  return (
    <MenuView title={m.native_voice_dictation_max()} actions={actions} onOpenMenu={() => setOpen(true)} onCloseMenu={() => setOpen(false)}
      onPressAction={({ nativeEvent }) => { if (Number(nativeEvent.event) !== minutes) limit.change(Number(nativeEvent.event)); }}>
      {/* Sem Pressable aqui dentro: ele roubaria o toque que abre o menu nativo. */}
      <View accessible accessibilityRole="button" accessibilityLabel={`${m.native_voice_dictation_max()}: ${max}`} style={styles.limitTouch}>
        <View style={styles.limit}>
          <Text style={[styles.limitText, { color }]}>{`/ ${max}`}</Text>
          <Icon name="ChevronDown" size={12} color={color} />
        </View>
      </View>
    </MenuView>
  );
}

// A faixa de gravação do app de PC (dictation.rs render_dictation): "Gravando", o tempo em m:ss,
// a onda de barras que anda da direita para a esquerda e o Cancelar, que descarta o áudio. Com `limit`, também o máximo,
// a linha de quanto já foi e, no último minuto, o aviso com mais tempo.
export const RecordingWave = memo(function RecordingWave({ rms, onCancel, limit }: {
  rms: SharedValue<number>; onCancel?: () => void; limit?: DictationLimit | null;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [slots, setSlots] = useState(0);
  const [seconds, setSeconds] = useState(0);
  const levels = useSharedValue<number[]>([]);
  const lastSample = useSharedValue(0);

  const startedAt = limit?.startedAt;
  useEffect(() => {
    const start = startedAt ?? Date.now();
    const tick = setInterval(() => setSeconds(Math.floor((Date.now() - start) / 1000)), 1000);
    return () => clearInterval(tick);
  }, [startedAt]);

  // A onda avança na UI mesmo quando o nível permanece igual entre as amostras.
  useFrameCallback(({ timestamp }) => {
    if (!slots || timestamp - lastSample.value < 55) return;
    lastSample.value = timestamp;
    const next = [...levels.value, rms.value];
    levels.value = next.length > slots ? next.slice(next.length - slots) : next;
  });

  const warning = !!limit?.lastMinute;
  const color = warning ? theme.tokens.status.warning : theme.tokens.accent.base;
  const minutes = limit ? limit.ceilingMs / 60_000 : 0;
  // O tempo sai em negrito dentro da frase traduzida.
  const [leftBefore, leftAfter] = warning ? m.dictation_time_left({ time: '\u0000' }).split('\u0000') : [];

  return (
    <View style={styles.row}>
      <View style={styles.header}>
        <View style={styles.dot} />
        <Text style={styles.label} accessibilityRole="text" accessibilityLiveRegion="polite">{m.dictation_recording()}</Text>
        <Text style={[styles.time, warning && { color }]}>{formatCountdown(seconds)}</Text>
        {limit ? <LimitMenu limit={limit} seconds={seconds} color={warning ? color : theme.tokens.text.secondary} /> : null}
        {onCancel ? (
          <Pressable onPress={onCancel} accessibilityRole="button" accessibilityLabel={m.native_dictation_cancel()} style={({ pressed }) => [styles.cancel, pressed && styles.pressed]}>
            <Text style={styles.cancelTxt}>{m.comum_cancelar()}</Text>
          </Pressable>
        ) : null}
      </View>
      <View
        style={styles.wave}
        accessibilityRole="progressbar"
        accessibilityLabel={m.native_dictation_level()}
        accessibilityValue={{ min: 0, max: 100 }}
        onLayout={(e) => setSlots(Math.min(160, Math.floor(e.nativeEvent.layout.width / (BAR + GAP))))}
      >
        {Array.from({ length: slots }, (_, i) => <Bar key={i} index={i} levels={levels} reduced={reduced} color={color} />)}
      </View>
      {limit ? (
        <View style={styles.track}>
          <View style={[styles.fill, { backgroundColor: color, width: `${Math.min(100, (seconds * 100_000) / limit.ceilingMs)}%` }]} />
        </View>
      ) : null}
      {limit && warning ? (
        <View style={styles.lastMinute}>
          <Text style={styles.leftText} accessibilityLiveRegion="polite">
            {leftBefore}
            <Text style={[styles.leftTime, { color }]}>{formatCountdown(Math.max(0, Math.ceil(limit.ceilingMs / 1000) - seconds))}</Text>
            {leftAfter}
          </Text>
          {minutes < DICTATION_MAX_MINUTES ? (
            <Pressable onPress={() => limit.change(Math.min(DICTATION_MAX_MINUTES, minutes + DICTATION_EXTRA_MINUTES))} accessibilityRole="button"
              style={({ pressed }) => [styles.moreTouch, pressed && styles.morePressed]}>
              <View style={[styles.more, { backgroundColor: withAlpha(theme.tokens.status.warning, 0.22) }]}>
                <Text style={[styles.moreText, { color }]}>
                  {`+${m.status_duration_minutes({ n: Math.min(DICTATION_MAX_MINUTES - minutes, DICTATION_EXTRA_MINUTES) })}`}
                </Text>
              </View>
            </Pressable>
          ) : null}
        </View>
      ) : null}
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  row: { gap: theme.base.space[1] },
  header: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], flexWrap: 'wrap' },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.status.error },
  label: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  time: { fontSize: theme.base.text.sm, fontFamily: theme.base.fontMono, color: theme.tokens.text.primary, fontVariant: ['tabular-nums'] },
  wave: { width: '100%', minWidth: 0, height: HEIGHT, flexDirection: 'row', alignItems: 'center', gap: GAP, overflow: 'hidden' },
  bar: { width: BAR, borderRadius: BAR },
  limitTouch: { minHeight: 44, justifyContent: 'center' },
  limit: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1],
    borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.fillSubtle },
  limitText: { fontSize: theme.base.text.xs, fontFamily: theme.base.fontMono, fontVariant: ['tabular-nums'] },
  track: { height: 3, marginTop: theme.base.space[1], borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.border.default, overflow: 'hidden' },
  fill: { height: 3, borderRadius: theme.base.radius.full },
  lastMinute: { minHeight: 44, flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  leftText: { flexShrink: 1, fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  leftTime: { fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] },
  moreTouch: { minHeight: 44, minWidth: 44, justifyContent: 'center' },
  morePressed: { opacity: 0.5 },
  more: { paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderRadius: theme.base.radius.full },
  moreText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  cancel: { minWidth: 44, minHeight: 44, marginLeft: 'auto', paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm, justifyContent: 'center' },
  pressed: { backgroundColor: theme.tokens.border.subtle },
  cancelTxt: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
}));
