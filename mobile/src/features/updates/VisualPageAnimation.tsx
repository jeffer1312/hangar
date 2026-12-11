import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { Icon } from '../../ui/Icon';
import { VisualModePicker, type VisualMode } from '../visual/VisualCompareSheet';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// A folha de comparação passa do Arrastar para a Página: a página inteira, com o que mudou marcado.
const STEPS = [0, 2.2];
const CYCLE = 7.4;
// Parada, mostra a Página: é o quadro que explica o recurso.
const STILL = 3;
const MODES: VisualMode[] = ['swipe', 'page'];
const MARK = '#ff5c9e';
const GREEN = '#1f9d55';
const noop = () => {};

/** A página de exemplo: barra lateral, título, o botão de novo pedido (verde no depois) e as linhas da tabela. */
function Page({ after, marks }: { after: boolean; marks: boolean }) {
  const { theme } = useUnistyles();
  const marked = (on: boolean) => (on && marks ? styles.mark : null);
  return (
    <View style={[styles.page, { backgroundColor: theme.tokens.bg.surface }]}>
      <View style={[styles.side, { backgroundColor: theme.tokens.bg.elevated, borderColor: theme.tokens.border.subtle }]} />
      <View style={styles.main}>
        <View style={styles.head}>
          <View style={[styles.title, { backgroundColor: theme.tokens.text.secondary }]} />
          <View style={[styles.button, { backgroundColor: after ? GREEN : theme.tokens.border.strong }, marked(after)]} />
        </View>
        {after ? <View style={[styles.filters, marked(true)]}>{[0, 1, 2].map((i) => <View key={i} style={[styles.filter, { backgroundColor: theme.tokens.border.strong }]} />)}</View> : null}
        {[0.9, 0.75, 0.9, 0.75, 0.9].map((w, i) => <View key={i} style={[styles.row, { width: `${w * 100}%`, backgroundColor: theme.tokens.border.strong }]} />)}
      </View>
    </View>
  );
}

export function VisualPageAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [inView, setInView] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (!focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !inView;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const mode = MODES[STEPS.filter((at) => t >= at).length - 1] ?? 'swipe';
  const inner = width - theme.base.space[3] * 2 - 2;
  const height = inner * 0.62;
  const enter = still ? undefined : FadeIn.duration(240);
  return (
    <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
      <VisualModePicker mode={mode} onPick={noop} page />
      <Animated.View key={mode} entering={enter} style={[styles.box, { height, borderColor: theme.tokens.border.subtle }]}>
        {mode === 'page' ? (
          <View style={styles.split}>
            <Page after={false} marks={false} />
            <View style={[styles.divider, { backgroundColor: theme.tokens.text.primary }]} />
            <Page after marks />
          </View>
        ) : <Page after={false} marks={false} />}
      </Animated.View>
      {mode === 'page' ? (
        <View style={[styles.action, { borderColor: theme.tokens.border.strong }]}>
          <Icon name="Globe" size={14} color={theme.tokens.text.secondary} />
          <Text style={[styles.actionText, { color: theme.tokens.text.secondary }]}>{m.visual_open_browser_pc()}</Text>
          <Text style={[styles.count, { color: MARK }]}>{m.visual_html_changed({ count: 3 })}</Text>
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: { gap: theme.base.space[2], padding: theme.base.space[3] },
  box: { borderWidth: 1, borderRadius: theme.base.radius.sm, overflow: 'hidden' },
  split: { flex: 1, flexDirection: 'row' },
  divider: { width: 2 },
  page: { flex: 1, flexDirection: 'row' },
  side: { width: '22%', borderRightWidth: 1 },
  main: { flex: 1, padding: theme.base.space[2], gap: theme.base.space[1] },
  head: { flexDirection: 'row', justifyContent: 'space-between', alignItems: 'center' },
  title: { height: 8, width: '35%', borderRadius: theme.base.radius.sm, opacity: 0.7 },
  button: { height: 12, width: '28%', borderRadius: theme.base.radius.sm },
  filters: { flexDirection: 'row', gap: theme.base.space[1] },
  filter: { height: 6, width: '20%', borderRadius: theme.base.radius.sm },
  row: { height: 6, borderRadius: theme.base.radius.sm },
  mark: { borderWidth: 2, borderColor: MARK, backgroundColor: 'rgba(255,92,158,0.13)' },
  action: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.sm,
    paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1] },
  actionText: { ...theme.type.meta },
  count: { ...theme.type.meta, marginLeft: 'auto' },
}));
