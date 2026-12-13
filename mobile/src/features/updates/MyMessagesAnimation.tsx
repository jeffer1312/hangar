import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { OwnMessagesPill } from '../../chat/OwnMessagesPill';
import { UserBubble } from '../../chat/UserBubble';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';

const STEPS = [1.5, 3, 4.5];
const noop = () => {};

export function MyMessagesAnimation({ width }: { width: number }) {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const focused = useIsFocused();
  const [visible, setVisible] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => {
    const sub = AppState.addEventListener('change', state => setActive(state === 'active'));
    return () => sub.remove();
  }, []);
  useEffect(() => {
    if (!focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [focused, active, paused, window.height]);
  const t = useScriptStep(STEPS, 6, 1.5, paused || reduced || !active || !focused || !visible);
  const sample = t < 1.5 || t >= 4.5 ? m.news_my_messages_third()
    : t < 3 ? m.news_my_messages_second() : m.news_my_messages_first();
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <View style={styles.conversation}>
      <UserBubble text={sample} />
      <Text style={styles.reply}>{m.news_my_messages_reply()}</Text>
    </View>
    <View style={styles.navigation}><OwnMessagesPill onPress={noop} disabled={t >= 3 && t < 4.5} /></View>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  stage: {
    height: 220, padding: theme.base.space[3], borderRadius: theme.base.radius.md,
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  conversation: { flex: 1, gap: theme.base.space[3] },
  reply: { ...theme.type.body, color: theme.tokens.text.secondary },
  navigation: { alignItems: 'center', paddingTop: theme.base.space[3] },
}));
