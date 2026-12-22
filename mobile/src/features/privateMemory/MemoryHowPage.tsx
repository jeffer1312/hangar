import { Stack } from 'expo-router';
import * as m from '@hangar/core/src/paraglide/messages';
import { Pagina } from '../config/Pagina';
import { MemoryColumn } from './MemoryTab';
import { MemoryVideo } from './MemoryVideo';
import { Foot, Group, Row, StepNumber } from './pageParts';

const STEPS = [
  [m.mobile_memory_step_1, m.mobile_memory_step_1_hint],
  [m.mobile_memory_step_2, m.mobile_memory_step_2_hint],
  [m.mobile_memory_step_3, m.mobile_memory_step_3_hint],
  [m.mobile_memory_step_4, m.mobile_memory_step_4_hint],
] as const;

/** "Como funciona": o vídeo e os quatro passos. */
export function MemoryHowPage() {
  return (
    <Pagina>
      <Stack.Screen options={{ title: m.mobile_memory_how_title() }} />
      <MemoryColumn>
        <MemoryVideo />
        <Group>
          {STEPS.map(([title, hint], i) => (
            <Row key={i} alignTop leading={<StepNumber n={i + 1} />} title={title()} description={hint()}
              label={`${i + 1}. ${title()}. ${hint()}`} />
          ))}
        </Group>
        <Foot>{m.mobile_memory_how_foot()}</Foot>
      </MemoryColumn>
    </Pagina>
  );
}
