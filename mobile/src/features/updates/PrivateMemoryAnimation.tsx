import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import * as m from '@hangar/core/src/paraglide/messages';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { PlainRow, SwitchRow } from '../dream/rows';
import { MachineGroup, MachineRow } from '../machines/MachineRows';
import { useScriptStep } from './scriptStep';

const steps = [1.8];

export function PrivateMemoryAnimation({ width }: { width: number }) {
  return <MemoryPreview width={width} semantic={false} />;
}

export function SemanticSearchAnimation({ width }: { width: number }) {
  return <MemoryPreview width={width} semantic />;
}

export function FirstPromptAnimation({ width }: { width: number }) {
  return <MemoryPreview width={width} semantic firstPrompt />;
}

export function EachMessageAnimation({ width }: { width: number }) {
  return <MemoryPreview width={width} semantic={false} eachMessage />;
}

export function MemorySyncAnimation({ width }: { width: number }) {
  return <MemoryPreview width={width} semantic={false} sync />;
}

export function TeamDecisionAnimation({ width }: { width: number }) {
  return <MemoryPreview width={width} semantic={false} team />;
}

export function MemoryHabitsAnimation({ width }: { width: number }) {
  return <MemoryPreview width={width} semantic={false} habits />;
}

function MemoryPreview({ width, semantic, firstPrompt, eachMessage, sync, team, habits }: { width: number; semantic: boolean; habits?: boolean; firstPrompt?: boolean; eachMessage?: boolean; sync?: boolean; team?: boolean }) {
  const stage = useRef<View>(null);
  const { height } = useWindowDimensions();
  const paused = useContext(WorkingMarkPaused);
  const focused = useIsFocused();
  const reduced = useReducedMotion();
  const [active, setActive] = useState(AppState.currentState === 'active');
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);
  useEffect(() => {
    if (!focused || paused || !active || reduced) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, h) => setVisible(h > 0 && y < height && y + h > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [active, focused, height, paused, reduced]);
  const still = reduced || paused || !focused || !active || !visible;
  const enabled = useScriptStep(steps, 6, 5, still) >= steps[0];
  return (
    <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={{ width, minHeight: 175 }}>
      {habits ? <MachineGroup>
        <Animated.View key={String(enabled)} entering={still ? undefined : FadeIn.duration(220)}>
          <PlainRow title={m.memory_habits_example()} description={enabled ? m.mobile_memory_habits_active() : m.mobile_memory_habits_watching()} />
          <MachineRow title={m.mobile_memory_habits_confidence({ n: enabled ? '70%' : '50%' })} />
        </Animated.View>
      </MachineGroup> : team ? <MachineGroup>
        <Animated.View key={String(enabled)} entering={still ? undefined : FadeIn.duration(220)}>
          <PlainRow title={enabled ? m.memory_team_review() : m.memory_team_draft()} description={m.memory_team_example()} />
          <MachineRow title={enabled ? m.memory_team_publish() : m.memory_team_preview()} action />
        </Animated.View>
      </MachineGroup> : eachMessage ? <MachineGroup>
        <SwitchRow title={m.native_memory_page_each_message()} description={m.native_memory_page_each_message_sub()}
          value={enabled} onChange={() => {}} />
        {enabled ? <Animated.View entering={still ? undefined : FadeIn.duration(220)}>
          <PlainRow title={m.memory_each_message_example()} description={m.memory_each_message_example_note()} />
        </Animated.View> : null}
      </MachineGroup> : firstPrompt ? <MachineGroup>
        <SwitchRow title={m.memory_first_prompt_title()} description={m.memory_first_prompt_hint()}
          value={!still && enabled} onChange={() => {}} />
        <MachineRow title={m.memory_semantic_confirm()} action />
      </MachineGroup> : sync ? <MachineGroup>
        <Animated.View key={String(enabled)} entering={still ? undefined : FadeIn.duration(220)}>
          <PlainRow title={m.memory_sync_news()} description={m.memory_sync_progress({
            confirmed: enabled ? 10 : 8, pending: enabled ? 0 : 2,
          })} />
          <MachineRow title={m.memory_sync_retry()} action />
        </Animated.View>
      </MachineGroup> : semantic ? <MachineGroup>
        <Animated.View key={String(enabled)} entering={still ? undefined : FadeIn.duration(220)}>
          <PlainRow title={m.memory_semantic_title()} description={enabled
            ? m.memory_semantic_ready({ indexed: 10, total: 10 }) : m.memory_semantic_indexing({ indexed: 3, total: 10 })} />
          <MachineRow title={enabled ? m.memory_semantic_disable() : m.memory_semantic_refresh()} action />
        </Animated.View>
      </MachineGroup> : <MachineGroup>
        <MachineRow title={m.memory_beta_title()} value={enabled ? m.memory_beta_on() : m.memory_beta_off()} />
        <Animated.View key={String(enabled)} entering={still ? undefined : FadeIn.duration(220)}>
          <MachineRow title={enabled ? m.memory_beta_notes() : m.memory_beta_impact()}
            description={enabled ? m.memory_beta_review() : m.memory_beta_intro()} />
        </Animated.View>
      </MachineGroup>}
    </View>
  );
}
