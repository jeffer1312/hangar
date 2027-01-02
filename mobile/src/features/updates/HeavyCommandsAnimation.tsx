import { useMemo } from 'react';
import { View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { heavyHeadline, type HeavyMachine } from '@hangar/core';
import { HeavyHeading, HeavyMachineCard } from '../machines/HeavyMachineCard';
import { superficie } from '../../theme/superficie';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `comandos-pesados`, no cartão da própria página: a máquina passa a ajudar, recebe o teste do notebook e mostra
// o tempo e o esforço enquanto ele roda.
const TAP = 1.2;
const SAVED = 1.8;
const RUN = 2.7;
const DONE = 6.7;
const CYCLE = 7.6;
const STEPS = [TAP, SAVED, RUN, DONE];
// Movimento reduzido: o teste rodando.
const STILL = RUN;
/** Segundos que o cartão parado mostra. */
const STILL_TIME = 7;
const GB = 1024 ** 3;
const noop = () => {};

/** Se ela já ajuda, se a escolha ainda está gravando e se o teste roda nela, no instante `t` do roteiro. */
export function frameAt(t: number): { helps: boolean; saving: boolean; running: boolean } {
  return { helps: t >= TAP, saving: t >= TAP && t < SAVED, running: t >= RUN && t < DONE };
}

export function HeavyCommandsAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const { helps, saving, running } = frameAt(useScriptStep(STEPS, CYCLE, STILL, still));
  const machine = useMemo((): HeavyMachine => ({
    role: helps && !saving ? 'help' : 'off', supported: true, os: 'linux', packages_ready: false, packages_command: '',
    running: running ? [{ id: 'news', command: 'cargo test', from: 'news', started_at: Date.now() / 1000 - (still ? STILL_TIME : 0) }] : [],
    last_at: null, disk_free: null, disk_needed: 0, cpu_pct: running ? 81 : 7, mem_total: 32 * GB, mem_available: (running ? 17 : 25) * GB,
  }), [helps, saving, running, still]);
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <WorkingMarkPaused.Provider value={still}>
      <HeavyHeading title={heavyHeadline([{ machine }])} />
      <HeavyMachineCard name={m.news_tags_sample_machine()} icon="Server" machine={machine} choosing={saving ? 'help' : undefined}
        nameOf={() => m.news_rows_sample_machine()} onChoose={noop} />
    </WorkingMarkPaused.Provider>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  // Altura reservada para a legenda em duas linhas: o palco não pula quando o texto troca.
  stage: { minHeight: 268, padding: theme.base.space[3], gap: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
}));
