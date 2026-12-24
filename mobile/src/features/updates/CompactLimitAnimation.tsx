import { Text, View } from 'react-native';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { COMPACT_LIMIT, compactPct, compactPoint } from '@hangar/core';
import { ContextBar } from '../../chat/ContextBar';
import { compactedText } from '../../chat/CompactedLine';
import { NoticeLine } from '../../chat/MessageList';
import { superficie } from '../../theme/superficie';
import { CompactLimitFace } from '../compactLimit/CompactLimit';
import { Slider } from '../config/Slider';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `limite-do-autocompact`: a conversa compacta cedo, o limite sobe no slider e o risco da barra anda junto.
const CYCLE = 7;
const OPEN = 1.4;
const LIMITS: readonly (readonly [number, number])[] = [[OPEN, 400], [2.6, 450], [2.9, 500], [3.2, 550], [3.5, 600]];
const STEPS = LIMITS.map(([at]) => at);
// Movimento reduzido: o limite já no lugar novo.
const STILL = 5;
const CONTEXT_K = 1000;
const USED_PCT = 20;
const COMPACTED = 367_000;

export function CompactLimitAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced);
  const limit = LIMITS.findLast(([at]) => t >= at)?.[1] ?? null;
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <NoticeLine text={compactedText(COMPACTED, CONTEXT_K * 1000)} />
    <View style={styles.body}>
      {limit !== null ? <Animated.View entering={reduced ? undefined : FadeIn.duration(220)} exiting={reduced ? undefined : FadeOut.duration(160)} style={styles.card}>
        <Text style={styles.label}>{m.ctx_contexto()}</Text>
        <ContextBar pct={USED_PCT} compact={compactPct(compactPoint(limit, CONTEXT_K), CONTEXT_K)} style={styles.bar} />
        <CompactLimitFace limit={limit} contextK={CONTEXT_K}>
          <Slider valor={limit} min={COMPACT_LIMIT.min} max={COMPACT_LIMIT.max} step={COMPACT_LIMIT.step} label={m.native_server_compact_limit()} onChange={() => {}} />
        </CompactLimitFace>
      </Animated.View> : null}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    gap: theme.base.space[1.5], padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  // Altura do quadro com o cartão: a novidade não pula quando ele abre.
  body: { minHeight: 210 },
  card: { gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.md, backgroundColor: superficie(theme, 0.9) },
  label: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  bar: { backgroundColor: superficie(theme, 0.8) },
}));
