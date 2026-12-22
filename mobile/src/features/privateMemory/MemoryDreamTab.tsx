import { useState } from 'react';
import { useRouter } from 'expo-router';
import {
  dismissDreamSuggestion, hasClaudeVersions, intlLocale, memoryDayText, putDreamConfig, type DreamConfig, type DreamRunSummary, type DreamStatus,
  type MemoryStats,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { hhmm } from '../assistant/model';
import type { Dream } from '../dream/useDream';
import { ClaudeModelSheet, claudeModelRows } from './ClaudeModel';
import { DreamReady, DreamStatusRow, useDreamFields } from './DreamFields';
import { DreamHero } from './DreamHero';
import { MemoryActivityBlock } from './MemoryActivityBlock';
import { useMemory } from './MemoryModel';
import { MEMORY_ROUTES } from './memoryRoutes';
import { ChoiceSheet, useSheet } from './MemorySheets';
import { MemoryTab } from './MemoryTab';
import { Foot, Group, Row, Section, Switch, Value } from './pageParts';
import type { Load } from './useMemoryPage';

/** "hoje 01:02"; `at` em segundos Unix. */
const whenText = (at: number) => `${memoryDayText(at)} ${hhmm(new Date(at * 1000))}`;

function lastText(runs: DreamRunSummary[] | null, status: DreamStatus): string {
  const last = runs?.find((run) => run.projects > 0);
  if (last) {
    return m.mobile_memory_dream_last({ when: whenText(last.at),
      projects: last.projects === 1 ? m.mobile_memory_projects_one() : m.mobile_memory_projects_many({ n: last.projects }) });
  }
  return status.last_round_at ? m.mobile_memory_dream_last_short({ when: whenText(Date.parse(status.last_round_at) / 1000) }) : m.mobile_memory_dream_never();
}

/** Sonho: o que está acontecendo agora, quando e como ele roda, as sugestões e a atividade recente. */
export function MemoryDreamTab() {
  const router = useRouter();
  const { d, page, runs } = useMemory();
  return (
    <MemoryTab>
      <DreamReady d={d}>{(config, status) => <>
        {status ? <DreamHero d={d} status={status} config={config} onPick={() => router.navigate(MEMORY_ROUTES.projects as never)}
          onChanges={(run) => router.push({ pathname: '/config/memoria-run', params: { run } } as never)} /> : <DreamStatusRow d={d} />}
        <When d={d} config={config} status={status} runs={runs} stats={page.stats} />
        {status ? <Suggestions d={d} status={status} /> : null}
      </>}</DreamReady>
      <MemoryActivityBlock activity={page.activity} onRetry={page.reloadData} />
    </MemoryTab>
  );
}

function When({ d, config, status, runs, stats }: {
  d: Dream; config: DreamConfig; status: DreamStatus | null; runs: DreamRunSummary[] | null; stats: Load<MemoryStats>;
}) {
  const machineSheet = useSheet<true>();
  const modelPicker = useSheet<'model' | 'effort'>();
  const fields = useDreamFields(d);
  // Servidores que não gravaram a última escolha de máquina: a escolha vale em todos.
  const [unconfirmed, setUnconfirmed] = useState<string[]>([]);
  const { servers, configs, busy } = d;
  const chooseMachine = (serverId: string) => {
    const machine = configs[serverId]?.this_machine;
    if (!machine) return;
    void d.act(async () => {
      const results = await Promise.allSettled(servers.map((s) => putDreamConfig(s, { machine })));
      const failed = servers.filter((_, i) => results[i].status === 'rejected').map((s) => m.dream_machine_unconfirmed({ server: s.label }));
      setUnconfirmed(failed);
      return failed.length ? failed.join('\n') : undefined;
    });
  };
  const problems = [...unconfirmed, ...servers.filter((s) => d.failures[s.id]).map((s) => `${s.label}: ${d.failures[s.id]}`)];
  const claude = hasClaudeVersions(config.models) && config.model ? {
    options: config.models, model: config.model, effort: config.effort, picker: modelPicker,
    modelTitle: m.mobile_memory_dream_model(), effortTitle: m.mobile_memory_dream_effort(),
  } : null;
  const reviewer = config.first_writer === 'openrouter' ? m.mobile_memory_writer_openrouter()
    : config.first_writer === 'codex' ? m.mobile_memory_writer_codex() : config.first_writer === 'api' ? m.mobile_memory_dream_own_api() : null;
  const week = stats.kind === 'ok' ? stats.data.dreams : undefined;
  const n = (v: number) => v.toLocaleString(intlLocale());
  return (
    <Section title={m.mobile_memory_dream_when()}>
      <Group plain>
        <Row title={m.mobile_memory_dream_nightly()} description={status ? lastText(runs, status) : undefined}
          right={<Switch value={config.enabled} label={m.mobile_memory_dream_nightly()} disabled={busy} onChange={(enabled) => void fields.put({ enabled })} />} />
        <Row title={m.dream_hour()} chevron disabled={busy} right={<Value text={config.hour} />} onPress={() => fields.show('hour')} />
        <Row title={m.dream_machine()} chevron disabled={busy} description={problems.length ? problems.join('\n') : m.mobile_memory_dream_machine_hint()}
          right={<Value text={config.machine ? d.labelOf(config.machine) : '—'} />} onPress={() => machineSheet.show(true)} />
        {claude ? claudeModelRows({ ...claude, busy, note: reviewer ? m.mobile_memory_dream_model_reserve({ name: reviewer }) : undefined }) : null}
        {/* Servidor sem memória privada ainda escreve o arquivo global de preferências pelo sonho. */}
        {status && !status.private_memory ? <Row title={m.dream_user_memory()} description={m.dream_user_memory_hint()}
          right={<Switch value={config.user_memory} label={m.dream_user_memory()} disabled={busy} onChange={(user_memory) => void fields.put({ user_memory })} />} /> : null}
      </Group>
      {week !== undefined ? <Foot>{week ? `${m.mobile_memory_stat_dreams()}: ${n(week.runs)} · ${m.mobile_memory_stat_dreams_detail({ n: n(week.notes_changed) })}`
        : m.mobile_memory_dreamer_offline()}</Foot> : null}
      {machineSheet.value ? <ChoiceSheet open={machineSheet.open} onClose={machineSheet.close} onGone={machineSheet.gone} title={m.dream_machine()}
        options={servers.map((s) => ({ id: s.id, title: s.label, disabled: !configs[s.id],
          selected: !!config.machine && configs[s.id]?.this_machine === config.machine }))}
        onPick={chooseMachine} /> : null}
      {claude ? <ClaudeModelSheet {...claude} defaultModel="sonnet" onChange={(patch) => void fields.put(patch)} /> : null}
      {fields.sheet}
    </Section>
  );
}

function Suggestions({ d, status }: { d: Dream; status: DreamStatus }) {
  const { dreamer, busy } = d;
  if (!status.suggestions.length) return null;
  return (
    <Section title={m.dream_suggestions()}>
      <Group plain>
        {status.suggestions.map((s, index) => <Row key={`${index}:${s.text}`} title={s.text}
          description={s.conflicts_with ? m.dream_suggestion_conflict({ line: s.conflicts_with }) : undefined}
          right={<Value tone="link" text={m.dream_dismiss()} />} disabled={busy || !dreamer}
          onPress={() => { if (dreamer) void d.act(() => dismissDreamSuggestion(dreamer, index)); }} />)}
      </Group>
      <Foot>{m.dream_suggestions_hint()}</Foot>
    </Section>
  );
}
