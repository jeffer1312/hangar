import { useEffect, useMemo, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { PeerState, StatusMachine, StatusSnapshot } from '@hangar/core';
import { Summary } from '../status/HealthSummary';
import { MachineRail } from '../status/MachineRail';
import { ActionButton } from '../status/StatusParts';
import { railItems } from '../status/machines';
import { superficie } from '../../theme/superficie';
import { withAlpha } from '../config/colors';
import { useScriptStep } from './scriptStep';
import { sample } from './HealthIconAnimation';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `saude-outras-maquinas`: o painel do ícone nesta máquina, com o trilho à esquerda; o toque vai ao notebook,
// que tem o número vermelho, e o painel passa a mostrar a memória dele quase no fim; depois volta.
const CYCLE = 6;
const TAP = 2;
const REMOTE = 2.6;
const BACK = 5;
// O toque some 0,4 s depois de a outra máquina aparecer.
const UNTAP = REMOTE + 0.4;
const AT = [TAP, REMOTE, UNTAP, BACK];
// Movimento reduzido e fora da tela: o notebook escolhido, com o problema à vista.
const STILL = 3.5;
const noop = () => {};

const machine = (id: string, label: string, here = false): StatusMachine =>
  ({ id, label, this_machine: here, state: 'ok', outdated: false, lan: false });
const MACHINES = [machine('este-pc', 'este-pc', true), machine('notebook', 'notebook'), machine('vm-delphi', 'vm-delphi')];

/** O retrato desta máquina com o bloco de máquinas e o das outras, como o ícone os teria lido. */
export function samples(): { local: StatusSnapshot; peers: Record<string, PeerState> } {
  return {
    local: { ...sample(58), machines: MACHINES },
    peers: { notebook: { snap: sample(94), at: Date.now() }, 'vm-delphi': { snap: sample(42), at: Date.now() } },
  };
}

/** Instante do roteiro em que o notebook está escolhido. */
export const remoteAt = (t: number): boolean => t >= REMOTE && t < BACK;

export function MachineRailAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const [measured, setMeasured] = useState(false);
  const focused = useIsFocused();
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (!focused || !active) return;
    const check = () => stage.current?.measureInWindow((x, y, w, height) => {
      setMeasured(true);
      setVisible(height > 0 && w > 0 && y < window.height && y + height > 0 && x < window.width && x + w > 0);
    });
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [focused, active, window.height, window.width]);
  const still = reduced || !active || !focused || !visible;
  // Antes da primeira medida o roteiro ainda não começou: o quadro é o do começo, não o parado.
  const t = useScriptStep(AT, CYCLE, STILL, still);
  const at = reduced || measured ? t : 0;
  const remote = remoteAt(at);
  const tapping = !still && at >= TAP && at < UNTAP;
  const items = useMemo(() => { const { local, peers } = samples(); return railItems(local, peers) ?? []; }, []);
  const shown = items[remote ? 1 : 0];
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <MachineRail items={items} selected={shown.id} onSelect={noop} />
    {tapping ? <Animated.View entering={FadeIn.duration(160)} style={styles.tap} /> : null}
    <Animated.View key={shown.id} entering={still ? undefined : FadeIn.duration(240)} style={styles.body}>
      {shown.snap ? <Summary snap={shown.snap} pills={false} go={noop} openStatus={noop} /> : null}
      <View style={styles.actions}>
        <ActionButton primary icon="Activity" label={remote ? m.mobile_status_open_on({ name: shown.label }) : m.status_pop_open()} onPress={noop} />
      </View>
    </Animated.View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  // Altura do quadro com o aviso: o painel não pula entre os passos.
  stage: { minHeight: 420, flexDirection: 'row', borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  body: { flex: 1, minWidth: 0, padding: theme.base.space[4], gap: theme.base.space[3] },
  actions: { flexDirection: 'row', justifyContent: 'flex-end' },
  // O dedo sobre o anel do notebook, o segundo do trilho.
  tap: { position: 'absolute', left: 18, top: 75, width: 28, height: 28, borderRadius: theme.base.radius.full, borderWidth: 2,
    borderColor: theme.tokens.accent.base, backgroundColor: withAlpha(theme.tokens.accent.base, 0.2) },
}));
