import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import * as m from '@hangar/core/src/paraglide/messages';
import { WebhookCard, WebhookRequestRow } from '../webhooks/WebhooksPieces';
import { useScriptStep } from './scriptStep';

const CYCLE = 6.4;
const ARRIVED = 1.6;
const REPLAYED = 3.8;
const STEPS = [ARRIVED, REPLAYED] as const;
const STILL = 4.5;

export function WebhooksConnectAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');

  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);

  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);

  const still = reduced || paused || !active || !focused || !visible;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const has502 = t >= ARRIVED;
  const has200 = t >= REPLAYED;
  const enter = still ? undefined : FadeIn.duration(220);

  return (
    <View
      ref={stage}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[
        styles.stage,
        { width, borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.7) },
      ]}
    >
      <WebhookCard
        name={m.webhooks_field_name_ph()}
        target="127.0.0.1:3000/api/webhooks/stripe"
        url="https://pc--hook.conta.hangar.dev.br/wh_9fK3xQ8mP2vL"
        paused={false}
        requestCount={(has502 ? 1 : 0) + (has200 ? 1 : 0)}
        lastStatus={has200 ? 200 : has502 ? 502 : null}
      />
      {has502 ? (
        <View style={[styles.list, { borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.bg.elevated }]}>
          {has200 ? (
            <Animated.View entering={enter}>
              <WebhookRequestRow method="POST" subpath="/events" status={200} durationMs={38} isReplay />
            </Animated.View>
          ) : null}
          <Animated.View entering={enter}>
            <WebhookRequestRow method="POST" subpath="/events" status={502} durationMs={3} />
          </Animated.View>
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    padding: theme.base.space[3],
    gap: theme.base.space[2],
  },
  list: {
    borderWidth: 1,
    borderRadius: theme.base.radius.sm,
    paddingHorizontal: theme.base.space[2],
  },
}));
