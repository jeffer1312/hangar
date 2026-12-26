import { View } from 'react-native';
import Animated, { LinearTransition, useAnimatedStyle, withTiming } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { sortTranscriptionModels, type TranscriptionModel } from '@hangar/core';
import { Pill } from '../config/PageHeader';
import { Segmented } from '../config/Segmented';
import { BlockHead, Box } from '../config/ServerConfigParts';
import { ModelRow } from '../config/TranscriptionModels';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `modelos-transcricao`: Medir é apertado, cada linha ganha o tempo, a ordem passa ao mais rápido e a marca vai para o primeiro.
const CYCLE = 6;
const PRESS = 0.6;
const START = 0.9;
const EACH = 0.6;
const REORDER = 3.7;
const CHOSEN = 4.6;
const STILL = 5;

// Em ordem de preço, a do começo.
const SAMPLES = [
  { id: 'openai/whisper-large-v3-turbo', name: 'Whisper Large V3 Turbo', price: 0.01, ms: 1200 },
  { id: 'cohere/transcribe-2', name: 'Cohere Transcribe 2', price: 0.09, ms: 900 },
  { id: 'mistralai/voxtral-mini-transcribe', name: 'Voxtral Mini Transcribe', price: 0.18, ms: 1400 },
  { id: 'mistralai/voxtral-mini-transcribe-3-1', name: 'Voxtral Mini Transcribe 3.1', price: 0.21, ms: 1100 },
];
const END = START + EACH * SAMPLES.length;
const STEPS = [PRESS, ...SAMPLES.map((_, i) => START + EACH * i), END, REORDER, CHOSEN];

const noop = () => {};

export function TranscriptionModelsAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const at = t >= START && t < END ? Math.floor((t - START) / EACH) : -1;
  const pressed = t >= PRESS && t < START;
  const order = t >= REORDER ? 'fastest' as const : 'cheapest' as const;
  const today = Date.now() / 1000;
  const models: TranscriptionModel[] = SAMPLES.map((x, i) => ({
    id: x.id, name: x.name, suggested: true, price_per_hour: x.price, measured: t >= START + EACH * (i + 1) ? { ms: x.ms, at: today } : null,
  }));
  const selected = SAMPLES[t >= CHOSEN ? 1 : 0].id;
  const press = useAnimatedStyle(() => ({ transform: [{ scale: withTiming(pressed ? 0.92 : 1, { duration: 140 }) }] }), [pressed]);
  const note = m.transcription_models_price_note();
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <View style={styles.head}>
      <BlockHead title={m.transcription_models_title()}
        help={at >= 0 ? `${m.transcription_models_measuring_progress({ n: at + 1, total: SAMPLES.length })} ${note}` : note}
        right={<Animated.View style={press}>
          <Pill label={at >= 0 ? m.transcription_models_stop() : m.transcription_models_measure()} onPress={noop} />
        </Animated.View>} />
    </View>
    <Segmented options={[{ v: 'fastest', label: m.transcription_models_fastest() }, { v: 'cheapest', label: m.transcription_models_cheapest() }]}
      value={order} label={m.transcription_models_title()} disabled={at >= 0} onChange={noop} />
    <Box>
      {sortTranscriptionModels(models, order).map((x) => <Animated.View key={x.id} layout={still ? undefined : LinearTransition.duration(320)}>
        <ModelRow model={x} selected={x.id === selected} running={SAMPLES[at]?.id === x.id} failed={false} disabled={false} onPress={noop} />
      </Animated.View>)}
    </Box>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    gap: theme.base.space[2], padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  // Cabe a linha do progresso em duas linhas: a lista não pula entre os passos.
  head: { minHeight: 68 },
}));
