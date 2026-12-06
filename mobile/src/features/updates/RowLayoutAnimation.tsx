import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { defaultRowLayout, findPiece, moveItem, type RowPiece, type RowViewLayout } from '@hangar/core';
import { SessionRow } from '../sessions/SessionRow';
import { superficie } from '../../theme/superficie';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { pieceName } from '../rowLayout/texts';
import { sampleRowSession } from '../rowLayout/sample';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `linhas-das-sessoes-celular`: a linha de sempre; o Modelo sai de Ocultos para a 2ª linha e pisca; depois o
// Plano entra na linha do nome e pisca.
const CYCLE = 6;
const MODEL = 1.4;
const PLAN = 3.4;
const STEPS = [MODEL, PLAN];
// Movimento reduzido: o fim, com as duas peças no lugar.
const STILL = 5;

const noop = () => {};

function place(view: RowViewLayout, piece: RowPiece, slot: 'line1' | 'line2', index: number): RowViewLayout {
  const at = findPiece(view, piece);
  const r = at ? moveItem(view, at, [slot, index]) : null;
  return r?.ok ? r.view : view;
}

export function RowLayoutAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const focused = useIsFocused();
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (!focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !visible;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const session = useMemo(() => sampleRowSession(theme.tokens.accent.base), [theme]);
  const frames = useMemo(() => {
    const base = defaultRowLayout(true).list;
    const withModel = place(base, 'model', 'line2', 1);
    return [base, withModel, place(withModel, 'plan', 'line1', 1)];
  }, []);
  const step = t >= PLAN ? 2 : t >= MODEL ? 1 : 0;
  const flash = still || step === 0 ? null : { piece: step === 1 ? 'model' as const : 'plan' as const, generation: step };
  const hidden = (['model', 'plan'] as const).filter((p, i) => step <= i);
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <WorkingMarkPaused.Provider value={still}>
      <SessionRow session={session} compact mostrarServidor={false} onPress={noop} layout={frames[step]} flash={flash} />
    </WorkingMarkPaused.Provider>
    <View style={styles.hidden}>
      <Text style={styles.caption}>{m.native_row_layout_slot_hidden()}</Text>
      {hidden.map((p) => <View key={p} style={styles.chip}><Text style={styles.chipText}>{pieceName(p)}</Text></View>)}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  // Altura do quadro mais alto (a linha com o Modelo na 2ª linha): o cartão não pula entre os passos.
  stage: {
    minHeight: 150, padding: theme.base.space[2], gap: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  hidden: { flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[3] },
  caption: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.muted },
  chip: { minHeight: 28, justifyContent: 'center', paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.full, borderWidth: 1,
    borderColor: theme.tokens.border.default, opacity: 0.7 },
  chipText: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
}));
