import { useRouter } from 'expo-router';
import * as m from '@hangar/core/src/paraglide/messages';
import { TourAnchor } from '../tour/TourAnchor';
import { ConfigReady } from './ConfigReady';
import { useMemory } from './MemoryModel';
import { WRITER_TEXT } from './MemoryWriterPage';
import { machinesText } from './MemoryMachinesPage';
import { MEMORY_ROUTES } from './memoryRoutes';
import { writerOf } from './memoryPageModel';
import { MemoryTab } from './MemoryTab';
import { Group, Row, Section, Switch, Value } from './pageParts';

/** Ajustes: ligar a memória, quem anota, como os agentes buscam e as máquinas. */
export function MemorySettingsTab() {
  const router = useRouter();
  const { d, page, sync, canSync } = useMemory();
  const { config, busy } = page;
  const machines = d.servers.length === 1 ? m.mobile_memory_machines_one() : m.mobile_memory_machines({ n: d.servers.length });
  const waiting = machinesText(sync.state);
  return (
    <MemoryTab>
      <ConfigReady page={page}>{() => null}</ConfigReady>
      <Group plain>
        {config.kind === 'ok' ? <Row title={m.mobile_memory_enabled()} description={d.servers.length ? machines : undefined}
          right={<Switch value={config.data.enabled} label={m.mobile_memory_toggle_label()} disabled={busy}
            onChange={(enabled) => void page.change({ enabled })} />} /> : null}
        <Row title={m.mobile_memory_how_title()} chevron onPress={() => router.push(MEMORY_ROUTES.how as never)} />
      </Group>
      {config.kind === 'ok' ? <Section title={m.mobile_memory_agents()}>
        <Group plain>
          <Row title={m.mobile_memory_writer()} description={m.mobile_memory_writer_hint()} chevron
            right={<Value text={WRITER_TEXT[writerOf(config.data.summary)].name()} />} onPress={() => router.push(MEMORY_ROUTES.writer as never)} />
          <TourAnchor id="settings-memory-semantic"><Row title={m.mobile_memory_search()} chevron
            right={<Value text={config.data.semantic ? m.mobile_memory_search_meaning() : m.mobile_memory_search_words()} />}
            onPress={() => router.push(MEMORY_ROUTES.search as never)} /></TourAnchor>
          {config.data.enabled ? <TourAnchor id="settings-memory-habits"><Row title={m.mobile_memory_habits()} description={m.mobile_memory_habits_title()} chevron
            onPress={() => router.push(MEMORY_ROUTES.habits as never)} /></TourAnchor> : null}
        </Group>
      </Section> : null}
      {canSync ? <Section title={m.mobile_memory_between_machines()}>
        <Group plain>
          <TourAnchor id="settings-memory-sync"><Row title={m.mobile_memory_machines_title()} description={waiting.text || undefined}
            descriptionTone={waiting.tone} chevron onPress={() => router.push(MEMORY_ROUTES.machines as never)} /></TourAnchor>
        </Group>
      </Section> : null}
    </MemoryTab>
  );
}
