import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

const CYCLE = 6.0;
const SENT = 2.0;
const ACCEPTED = 4.0;
const STEPS = [SENT, ACCEPTED] as const;
const STILL = 4.5;

type Step = 'pick' | 'sent' | 'accepted';

function stepAt(t: number): Step {
  if (t >= ACCEPTED) return 'accepted';
  if (t >= SENT) return 'sent';
  return 'pick';
}

export function CompanyConnectAnimation({ width }: { width: number }) {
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
  const step = stepAt(t);
  const enter = still ? undefined : FadeIn.duration(220);
  const exit = still ? undefined : FadeOut.duration(160);
  const compact = width < 400;

  return (
    <View
      ref={stage}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[
        styles.stage,
        compact && styles.compactPad,
        { width, borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.7) },
      ]}
    >
      <View
        style={[
          styles.card,
          compact && styles.compactPad,
          { borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.9) },
        ]}
      >
        <View style={styles.rowBetween}>
          <View style={styles.inline}>
            <Icon name="Users" size={14} color={theme.tokens.accent.base} />
            <Text style={[styles.title, { color: theme.tokens.text.primary }]} numberOfLines={1}>
              {m.company_share_colleagues()}
            </Text>
          </View>
          <Text style={[styles.meta, { color: theme.tokens.text.muted }]} numberOfLines={1}>
            {m.company_share_tab_pair()}
          </Text>
        </View>
        <View style={styles.chips}>
          {([
            ['@ana', true, step !== 'pick'],
            ['@carlos', true, false],
            ['@julia', false, false],
          ] as const).map(([name, online, picked]) => (
            <View
              key={name}
              style={[
                styles.chip,
                {
                  borderColor: picked ? theme.tokens.accent.base : theme.tokens.border.subtle,
                  backgroundColor: picked ? theme.tokens.accent.dim : superficie(theme, 0.6),
                },
              ]}
            >
              <View style={[styles.dot, { backgroundColor: online ? theme.tokens.status.success : theme.tokens.text.muted }]} />
              <Text style={[styles.chipText, { color: picked ? theme.tokens.text.primary : theme.tokens.text.secondary }]}>
                {name}
              </Text>
            </View>
          ))}
        </View>
      </View>

      <View style={styles.outcome}>
        {step === 'pick' ? (
          <Animated.View key="pick" entering={enter} exiting={exit} style={[styles.banner, { borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.85) }]}>
            <Text style={[styles.meta, { color: theme.tokens.text.muted }]}>{m.company_share_tab_pair()}</Text>
            <View style={[styles.pill, { backgroundColor: theme.tokens.accent.base }]}>
              <Text style={[styles.pillText, { color: theme.tokens.text.inverse }]}>{m.company_share_send_btn()}</Text>
            </View>
          </Animated.View>
        ) : step === 'sent' ? (
          <Animated.View key="sent" entering={enter} exiting={exit} style={[styles.banner, { borderColor: theme.tokens.accent.base, backgroundColor: theme.tokens.accent.dim }]}>
            <Text style={[styles.chipText, { color: theme.tokens.text.primary }]}>{m.company_inbox_badge({ n: '1' })}</Text>
            <Text style={[styles.chipText, { color: theme.tokens.accent.base }]}>{m.company_inbox_respond_pair()}</Text>
          </Animated.View>
        ) : (
          <Animated.View key="accepted" entering={enter} exiting={exit} style={[styles.banner, { borderColor: theme.tokens.status.success, backgroundColor: superficie(theme, 0.9) }]}>
            <View style={styles.inline}>
              <Icon name="Check" size={14} color={theme.tokens.status.success} />
              <Text style={[styles.chipText, { color: theme.tokens.text.primary }]}>{m.company_inbox_accepted_pair()}</Text>
            </View>
          </Animated.View>
        )}
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: { height: 148, borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], justifyContent: 'space-between' },
  card: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  compactPad: { padding: theme.base.space[2] },
  rowBetween: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  inline: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  title: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  meta: { fontSize: theme.base.text.xxs },
  chips: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1.5] },
  chip: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1] },
  dot: { width: 6, height: 6, borderRadius: theme.base.radius.full },
  chipText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  outcome: { minHeight: 38, justifyContent: 'center' },
  banner: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', borderWidth: 1, borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2] },
  pill: { borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5] },
  pillText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
}));
