import { View } from 'react-native';
import Animated, { FadeIn } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { LiveVoiceDone } from '@hangar/core';
import { VoiceDone } from '../voice/VoiceDone';
import { VoiceProviders } from '../voice/VoiceProviders';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `voz-codex-ou-google`: a escolha passa do Codex ao Google e o pedido falado aparece feito.
const CYCLE = 6;
const GOOGLE = 1.8;
const DONE = 3.6;
const STILL = 5;
const STEPS = [GOOGLE, DONE] as const;
const PROVIDERS = [{ id: 'codex', available: true, reason: null }, { id: 'google', available: true, reason: null }];
const noop = () => {};

export function VoiceProvidersAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const done: LiveVoiceDone[] = [{ id: 1, text: m.news_voice_providers_done(), asked: m.news_voice_providers_asked(), at: new Date(2026, 0, 1, 9, 30).getTime(), session: null }];
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <VoiceProviders providers={PROVIDERS} chosen={t >= GOOGLE ? 'google' : 'codex'} account="" disabled={false} onChoose={noop} onSignIn={noop} onTerms={noop} />
    <View style={styles.done}>
      {t >= DONE ? <Animated.View entering={still ? undefined : FadeIn.duration(220)}><VoiceDone items={done} /></Animated.View> : null}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    gap: theme.base.space[2], padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  // O lugar do cartão fica reservado: a novidade não muda de altura entre os passos.
  done: { minHeight: 104 },
}));
