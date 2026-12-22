import { Stack } from 'expo-router';
import { hasClaudeVersions, type MemoryConfig } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Pagina } from '../config/Pagina';
import { ClaudeModelSheet, claudeModelRows } from './ClaudeModel';
import { ChoiceSheet, useSheet } from './MemorySheets';
import { ConfigReady } from './ConfigReady';
import { MemoryColumn } from './MemoryTab';
import { Group, OptionRow, Row, Section, Value } from './pageParts';
import { WRITERS, writerAvailable, writerMode, writerModels, writerOf, type WriterId } from './memoryPageModel';
import { useMemoryPage, useMemoryServer } from './useMemoryPage';

export const WRITER_TEXT: Record<WriterId, { name: () => string; hint: () => string }> = {
  dream_api: { name: m.mobile_memory_writer_anthropic, hint: m.mobile_memory_writer_anthropic_hint },
  openrouter: { name: m.mobile_memory_writer_openrouter, hint: m.mobile_memory_writer_openrouter_hint },
  claude: { name: m.mobile_memory_writer_claude, hint: m.mobile_memory_writer_local_hint },
  codex: { name: m.mobile_memory_writer_codex, hint: m.mobile_memory_writer_local_hint },
  session: { name: m.mobile_memory_writer_session, hint: m.mobile_memory_writer_session_hint },
  manual: { name: m.mobile_memory_writer_manual, hint: m.mobile_memory_writer_manual_hint },
};

/** "Quem anota": quem escreve as notas depois da conversa e o modelo dele (com o esforço, no Claude). */
export function MemoryWriterPage() {
  const page = useMemoryPage(useMemoryServer());
  return (
    <Pagina>
      <Stack.Screen options={{ title: m.mobile_memory_writer() }} />
      <MemoryColumn>
        <ConfigReady page={page}>{(data) => <Writer data={data} page={page} />}</ConfigReady>
      </MemoryColumn>
    </Pagina>
  );
}

function Writer({ data, page: { busy, change } }: { data: MemoryConfig; page: ReturnType<typeof useMemoryPage> }) {
  const sheet = useSheet<true>();
  const picker = useSheet<'model' | 'effort'>();
  const current = writerOf(data.summary);
  const models = writerModels(data);
  const model = data.effective_summary_model ?? data.summary_model ?? '';
  const name = WRITER_TEXT[current].name();
  const modelTitle = m.mobile_memory_writer_model({ name });
  const claude = current === 'claude' && models && hasClaudeVersions(models) ? {
    options: models, model, effort: data.summary_effort, picker, modelTitle, effortTitle: m.mobile_memory_writer_effort({ name }),
  } : null;
  return <>
    <Group plain>
      {WRITERS.map((id) => <OptionRow key={id} title={WRITER_TEXT[id].name()} description={WRITER_TEXT[id].hint()} checked={id === current}
        disabled={busy || (id !== current && !writerAvailable(id, data))}
        onPress={() => void change({ enabled: data.enabled, summary: writerMode(id) })} />)}
    </Group>
    {claude ? <Section title={modelTitle}>
      <Group plain>{claudeModelRows({ ...claude, busy })}</Group>
      <ClaudeModelSheet {...claude} defaultModel="haiku" onChange={(patch) => void change({ enabled: data.enabled,
        ...(patch.model === undefined ? {} : { summary_model: patch.model }), ...(patch.effort === undefined ? {} : { summary_effort: patch.effort }) })} />
    </Section> : models && (models.length || model) ? <Group plain>
      <Row title={modelTitle} chevron disabled={busy || !models.length} right={<Value text={model || '—'} />} onPress={() => sheet.show(true)} />
    </Group> : null}
    {sheet.value ? <ChoiceSheet open={sheet.open} onClose={sheet.close} onGone={sheet.gone} title={modelTitle}
      options={[{ id: '', title: m.mobile_memory_model_default(), selected: !data.summary_model },
        ...(models ?? []).map((o) => ({ id: o.id, title: o.label, selected: o.id === data.summary_model }))]}
      onPick={(id) => void change({ enabled: data.enabled, summary_model: id })} /> : null}
  </>;
}
