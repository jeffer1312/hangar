import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeInDown, FadeOutUp, ZoomIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { HangarMark } from '../../ui/HangarMark';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { CompanyInvitesGlyph } from '../company/CompanyInvitesBanner';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

const CYCLE = 6.5;
const TOAST = 1.2;
const LEFT = 4.6;
const STEPS = [TOAST, LEFT] as const;
// Quadro parado: o aviso na tela e o número já no ícone.
const STILL = 2.5;

type Step = 'idle' | 'toast' | 'badge';

function stepAt(t: number): Step {
  if (t >= LEFT) return 'badge';
  if (t >= TOAST) return 'toast';
  return 'idle';
}

export function CompanyInvitesBarAnimation({ width }: { width: number }) {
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
  const compact = width < 400;
  const enter = still ? undefined : FadeInDown.duration(260);
  const exit = still ? undefined : FadeOutUp.duration(200);
  const pop = still ? undefined : ZoomIn.duration(240);
  const count = step === 'idle' ? 0 : 1;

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
      <View style={[styles.bar, { borderColor: theme.tokens.border.subtle }]}>
        <HangarMark size={20} color={theme.tokens.accent.base} />
        <Text style={[styles.brand, { color: theme.tokens.text.primary }]}>{m.native_brand()}</Text>
        <View style={styles.spacer} />
        <View style={styles.iconBox}>
          {count > 0 ? <Animated.View key="ring" entering={pop} style={[styles.ring, { backgroundColor: theme.tokens.accent.dim }]} /> : null}
          <CompanyInvitesGlyph count={count} />
        </View>
        <View style={styles.iconBox}>
          <Icon name="Settings" size={20} color={theme.tokens.text.secondary} />
        </View>
      </View>

      <View style={styles.toastArea}>
        {step === 'toast' ? (
          <Animated.View
            key="toast"
            entering={enter}
            exiting={exit}
            style={[styles.toast, { borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.bg.elevated }]}
          >
            <View style={styles.toastText}>
              <Text style={[styles.toastTitle, { color: theme.tokens.text.primary }]} numberOfLines={1}>{m.company_invite_toast_title()}</Text>
              <Text style={[styles.toastBody, { color: theme.tokens.text.secondary }]} numberOfLines={2}>
                {m.company_invite_toast_pair({ who: m.news_demo_colleague(), sessao: m.news_demo_session() })}
              </Text>
            </View>
            <View style={[styles.action, { backgroundColor: theme.tokens.text.primary }]}>
              <Text style={[styles.actionText, { color: theme.tokens.bg.elevated }]} numberOfLines={1}>{m.company_invite_toast_open()}</Text>
            </View>
          </Animated.View>
        ) : null}
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: { height: 148, borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  compactPad: { padding: theme.base.space[2] },
  bar: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], borderBottomWidth: 1, paddingLeft: theme.base.space[1] },
  brand: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  spacer: { flex: 1 },
  iconBox: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  ring: { position: 'absolute', width: 36, height: 36, borderRadius: theme.base.radius.full },
  toastArea: { flex: 1, justifyContent: 'flex-start' },
  toast: {
    flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.lg,
    paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    shadowColor: '#000', shadowOpacity: 0.25, shadowRadius: 12, shadowOffset: { width: 0, height: 4 }, elevation: 6,
  },
  toastText: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  toastTitle: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  toastBody: { fontSize: theme.base.text.xxs },
  action: { borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1] },
  actionText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
}));
