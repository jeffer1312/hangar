import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { EtapaFerramenta } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { ComputerRunView } from '../../chat/tools/ComputerRun';
import { UserBubble } from '../../chat/UserBubble';
import { superficie } from '../../theme/superficie';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useScriptStep } from './scriptStep';

// Roteiro do `computer-steps`: as etapas entram uma a uma e, no fim, o cartão se recolhe numa linha.
const CYCLE = 6.4;
const DONE = 4.8;
// Movimento reduzido: o cartão aberto com todas as etapas.
const STILL = 4.4;
const SECONDS = 24;
// Em que instante do roteiro cada linha chega; `t` é o segundo que o cartão mostra.
const LINES: readonly { at: number; t: number; phase?: string; action?: string; target?: () => string }[] = [
  { at: 0, t: 0, phase: 'connecting' },
  { at: 0.7, t: 3, action: 'window', target: () => 'Hangar' },
  { at: 1.2, t: 5, phase: 'reading' },
  { at: 1.7, t: 8, action: 'click', target: () => m.news_computer_steps_button() },
  { at: 2.2, t: 10, phase: 'deciding' },
  { at: 2.7, t: 13, action: 'click', target: () => m.news_computer_steps_icon() },
  { at: 3.2, t: 15, phase: 'reading' },
  { at: 3.7, t: 18, action: 'type', target: () => m.news_computer_steps_field() },
  { at: 4.2, t: 20, phase: 'reading' },
];
const STEPS = [...LINES.map((line) => line.at).filter((at) => at > 0), DONE];

export function ComputerStepsAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !visible;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const done = t >= DONE;
  const shown = LINES.filter((line) => t >= line.at).length;
  const { steps, since } = useMemo(() => {
    const steps = LINES.slice(0, shown).map(({ at: _at, target, ...line }): EtapaFerramenta => ({ ...line, message: '', ...(target && { target: target() }) }));
    return { steps, since: Date.now() - LINES[shown - 1].t * 1000 };
  }, [shown]);
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <UserBubble text={m.news_computer_steps_ask()} />
    <WorkingMarkPaused.Provider value={still}>
      <ComputerRunView phase={done ? 'done' : 'running'} goal={m.news_computer_steps_goal()} machine={m.news_connect_sample_machine()} steps={steps}
        since={since} seconds={SECONDS} open={!done} freshFrom={0} />
    </WorkingMarkPaused.Provider>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura do cartão aberto com todas as etapas: o quadro não pula quando ele se recolhe.
  stage: {
    minHeight: 330, gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
