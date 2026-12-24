import { useMemo } from 'react';
import { View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import type { SubagentRun } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../../theme/superficie';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { Card, Section } from '../activity/ActivityParts';
import { EndedRow, RunningCards, type RunningItem } from '../activity/SubagentRows';
import { useScriptStep } from './scriptStep';
import { useStageStill } from './useStageStill';

// Roteiro do `atividade-do-celular`: dois subagentes trabalham, a ação de um muda, e ele passa para Terminados.
const CYCLE = 7;
const SWITCH = 1.6;
const END = 3.4;
const STEPS = [SWITCH, END];
// Movimento reduzido: um rodando e o outro já terminado.
const STILL = 5;
// Há quanto tempo cada um trabalha quando o ciclo começa, em segundos.
const FIRST_AGE = 74;
const SECOND_AGE = 31;

const noop = () => {};
const sample = (id: string, startedAt: number, toolCalls: number, name: string, target: string): SubagentRun => ({
  agentId: id, agentType: null, prompt: null, startedAt: new Date(startedAt * 1000).toISOString(), updatedAt: '', mtime: 0, toolCalls, tools: [], recent: [{ name, target }], lastText: '',
});
const running = (run: SubagentRun, title: string, since: number): RunningItem =>
  ({ key: run.agentId, title, role: '', model: '', since, run, problem: '', onOpen: noop, trailing: null, stopping: false });

export function ActivityScreenAnimation({ width }: { width: number }) {
  const { stage, still } = useStageStill();
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const now = useMemo(() => Date.now() / 1000, []);
  const ended = t >= END;
  const first = t < SWITCH ? sample('first', now - FIRST_AGE, 11, 'Read', 'voice.rs') : sample('first', now - FIRST_AGE, 12, 'Grep', 'transcribe');
  const second = sample('second', now - SECOND_AGE, 4, 'Bash', 'npm test');
  const items = [...(ended ? [] : [running(first, m.news_codex_agent_explore(), now - FIRST_AGE)]), running(second, m.news_codex_agent_task(), now - SECOND_AGE)];
  return (
    <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <WorkingMarkPaused.Provider value={still}>
        <Section title={m.activity_section_running()} count={items.length}><RunningCards items={items} /></Section>
        {ended ? (
          <Section title={m.activity_section_finished()} count={1}>
            <Card quiet>
              <EndedRow divided={false} item={{ run: first, title: m.news_codex_agent_explore(), model: '', outcome: 'ok', at: now * 1000, midnight: new Date(now * 1000).setHours(0, 0, 0, 0),
                note: '', problem: '', arrived: !still, onOpen: noop, trailing: null, stopping: false }} />
            </Card>
          </Section>
        ) : null}
      </WorkingMarkPaused.Provider>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  // Altura do quadro mais alto, com as duas seções: o cartão não pula entre os passos.
  stage: {
    minHeight: 250, gap: theme.base.space[4], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
