import { useState } from 'react';
import { View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import {
  dismissDreamSuggestion, hasClaudeVersions, intlLocale, memoryDayText, parseDreamCap, putDreamConfig,
  startDream, validDreamHour, type DreamConfigPatch, type DreamRunSummary,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../../ui/Toast';
import { Collapse, DisclosureChevron, usePalette } from '../assistant/AssistantPageParts';
import { hhmm } from '../assistant/model';
import { ApiKeyPickerRow } from '../apiKeys/ApiKeyPickerRow';
import { ProgressCard } from '../dream/ProgressCard';
import type { useDream } from '../dream/useDream';
import { DreamProjectsBlock } from './DreamProjectsBlock';
import { ClaudeModelSheet, claudeModelRows } from './ClaudeModel';
import { ChoiceSheet, InputSheet, useSheet } from './MemorySheets';
import { Foot, Group, Row, Section, StateRow, Switch, Value } from './pageParts';
import { capFillPercent, usd } from './memoryPageModel';

type Dream = ReturnType<typeof useDream>;
/** "hoje 01:02", como no mock; `at` em segundos Unix. */
const whenText = (at: number) => `${memoryDayText(at)} ${hhmm(new Date(at * 1000))}`;
type Field = 'hour' | 'project_cap_usd' | 'month_cap_usd' | 'api_key';

/** "Sonho": ligar à noite, horário, máquina, projetos, gasto do mês com a chave e os tetos. */
export function MemoryDreamBlock({ d, runs }: { d: Dream; runs: DreamRunSummary[] | null }) {
  const router = useRouter();
  const p = usePalette();
  const machineSheet = useSheet<true>();
  const modelPicker = useSheet<'model' | 'effort'>();
  const fieldSheet = useSheet<Field>();
  const [projectsOpen, setProjectsOpen] = useState(false);
  const [dreamBound, setDreamBound] = useState(false);
  // Servidores que não gravaram a última escolha de máquina: a escolha vale em todos.
  const [unconfirmed, setUnconfirmed] = useState<string[]>([]);
  const { config, status, dreamer, servers, configs, busy } = d;
  const title = m.mobile_memory_dream();

  if (d.error && !status) {
    return <Section title={title}><StateRow error text={d.error} retryLabel={m.lista_tentar_novamente()} onRetry={() => void d.reload()} /></Section>;
  }
  if (!config || !status) return <Section title={title}><StateRow text={m.comum_carregando()} /></Section>;

  const locale = intlLocale();
  const put = (patch: DreamConfigPatch) => (dreamer ? d.act(() => putDreamConfig(dreamer, patch)) : Promise.resolve(false));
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
  const save = (field: Field, text: string): Promise<boolean> | boolean => {
    if (field === 'hour') {
      if (!validDreamHour(text.trim())) { toast.erro(m.dream_invalid_hour()); return false; }
      return put({ hour: text.trim() });
    }
    if (field === 'api_key') return text.trim() ? put({ api_key: text.trim() }) : true;
    const value = parseDreamCap(text);
    // Só o teto do mês aceita vazio (sem teto).
    if (value === undefined || (value === null && field === 'project_cap_usd')) { toast.erro(m.dream_invalid_cap()); return false; }
    return put(value !== null && field === 'project_cap_usd' ? { project_cap_usd: value } : { month_cap_usd: value });
  };

  const last = runs?.[0];
  const dreaming = status.projects.filter((x) => x.enabled).length;
  const lastText = config.enabled && status.projects.length && !dreaming ? m.mobile_memory_dream_no_project() : last
    ? m.mobile_memory_dream_last({ when: whenText(last.at),
      projects: last.projects === 1 ? m.mobile_memory_projects_one() : m.mobile_memory_projects_many({ n: last.projects }) })
    : status.last_round_at ? m.mobile_memory_dream_last_short({ when: whenText(Date.parse(status.last_round_at) / 1000) }) : m.mobile_memory_dream_never();
  const problems = [...unconfirmed, ...servers.filter((s) => d.failures[s.id]).map((s) => `${s.label}: ${d.failures[s.id]}`)];
  const spent = status.month.key_usd;
  const cap = config.month_cap_usd;
  const fieldTitle: Record<Field, string> = {
    hour: m.dream_hour(), project_cap_usd: m.mobile_memory_dream_project_cap(), month_cap_usd: m.mobile_memory_dream_month_cap(), api_key: m.dream_key(),
  };
  const fieldValue: Record<Field, string> = {
    hour: config.hour, project_cap_usd: String(config.project_cap_usd), month_cap_usd: cap === null ? '' : String(cap), api_key: '',
  };
  const field = fieldSheet.value;
  const claude = hasClaudeVersions(config.models) && config.model ? {
    options: config.models, model: config.model, effort: config.effort, picker: modelPicker,
    modelTitle: m.mobile_memory_dream_model(), effortTitle: m.mobile_memory_dream_effort(),
  } : null;
  const reviewer = config.first_writer === 'openrouter' ? m.mobile_memory_writer_openrouter()
    : config.first_writer === 'codex' ? m.mobile_memory_writer_codex() : config.first_writer === 'api' ? m.mobile_memory_dream_own_api() : null;

  return (
    <Section title={title}>
      <Group>
        <Row icon="Moon" accent title={m.mobile_memory_dream_nightly()} description={lastText}
          right={<Switch value={config.enabled} label={m.mobile_memory_dream_nightly()} disabled={busy} onChange={(enabled) => void put({ enabled })} />} />
        {/* Servidor sem memória privada ainda escreve o arquivo global de preferências pelo sonho. */}
        {!status.private_memory ? <Row title={m.dream_user_memory()} description={m.dream_user_memory_hint()}
          right={<Switch value={config.user_memory} label={m.dream_user_memory()} disabled={busy} onChange={(user_memory) => void put({ user_memory })} />} /> : null}
        <Row title={m.dream_hour()} chevron disabled={busy} right={<Value text={config.hour} />} onPress={() => fieldSheet.show('hour')} />
        <Row title={m.dream_machine()} chevron disabled={busy} description={problems.length ? problems.join('\n') : m.mobile_memory_dream_machine_hint()}
          right={<Value text={config.machine ? d.labelOf(config.machine) : '—'} />} onPress={() => machineSheet.show(true)} />
        {claude ? claudeModelRows({ ...claude, busy, note: reviewer ? m.mobile_memory_dream_model_reserve({ name: reviewer }) : undefined }) : null}
      </Group>
      <Group style={styles.gap}>
        <Row icon="CircleDollarSign" accent title={m.mobile_memory_stat_month()}
          description={cap === null ? m.mobile_memory_dream_spent_no_cap({ spent: usd(spent, locale) })
            : m.mobile_memory_dream_spent_of({ spent: usd(spent, locale), cap: usd(cap, locale) })}
          below={cap === null ? null : <View style={styles.barBox}>
            <View style={[styles.track, { backgroundColor: p.s3 }]}>
              <View style={[styles.fill, { backgroundColor: p.acc, width: `${capFillPercent(spent, cap)}%` }]} />
            </View>
          </View>} />
        <ApiKeyPickerRow page server={dreamer} feature="memory_dream" title={m.dream_key()} description="" disabled={busy}
          onBoundChange={setDreamBound} onChanged={() => void d.reload()} />
        {!dreamBound ? <Row title={m.dream_key()} description={m.dream_key_hint()} chevron disabled={busy}
          right={<Value text={config.api_key || '—'} />} onPress={() => fieldSheet.show('api_key')} /> : null}
        <Row title={m.mobile_memory_dream_project_cap()} chevron disabled={busy} right={<Value text={usd(config.project_cap_usd, locale)} />}
          onPress={() => fieldSheet.show('project_cap_usd')} />
        <Row title={m.mobile_memory_dream_month_cap()} chevron disabled={busy} right={<Value text={cap === null ? m.mobile_memory_no_cap() : usd(cap, locale)} />}
          onPress={() => fieldSheet.show('month_cap_usd')} />
      </Group>
      <Foot>{m.mobile_memory_dream_cap_foot()}</Foot>
      {/* Depois do custo, como no mock: a dica de quem paga fala da chave "acima". */}
      {status.projects.length ? <Group style={styles.gap}>
        <Row title={m.mobile_memory_dream_projects()}
          label={`${m.mobile_memory_dream_projects()}, ${m.mobile_memory_dream_projects_count({ on: dreaming, total: status.projects.length })}`}
          right={<><Value text={m.mobile_memory_dream_projects_count({ on: dreaming, total: status.projects.length })} />
            <DisclosureChevron open={projectsOpen} size={17} color={p.ter} /></>}
          onPress={() => setProjectsOpen((v) => !v)} />
      </Group> : null}
      {/* Sem projeto ainda, "Projetos novos" fica à vista: é a escolha de como os primeiros vão entrar. */}
      {status.projects.length ? <Collapse open={projectsOpen}><DreamProjectsBlock d={d} /></Collapse> : <DreamProjectsBlock d={d} />}
      {d.progress || d.finished ? <View style={styles.gap}>
        <ProgressCard live={d.progress} finished={d.finished} busy={busy} onStop={d.stop} nextHour={config.enabled ? config.hour : null}
          onChanges={(run) => router.push({ pathname: '/config/memoria-run', params: { run } } as never)}
          onRetry={() => { if (dreamer) void d.act(() => startDream(dreamer)); }} />
      </View> : null}
      {status.suggestions.length ? <Group style={styles.gap}>
        {status.suggestions.map((s, index) => <Row key={`${index}:${s.text}`} title={s.text}
          description={s.conflicts_with ? m.dream_suggestion_conflict({ line: s.conflicts_with }) : undefined}
          right={<Value tone="link" text={m.dream_dismiss()} />} disabled={busy || !dreamer}
          onPress={() => { if (dreamer) void d.act(() => dismissDreamSuggestion(dreamer, index)); }} />)}
      </Group> : null}
      {machineSheet.value ? <ChoiceSheet open={machineSheet.open} onClose={machineSheet.close} onGone={machineSheet.gone} title={m.dream_machine()}
        options={servers.map((s) => ({ id: s.id, title: s.label, disabled: !configs[s.id],
          selected: !!config.machine && configs[s.id]?.this_machine === config.machine }))}
        onPick={chooseMachine} /> : null}
      {claude ? <ClaudeModelSheet {...claude} defaultModel="sonnet" onChange={(patch) => void put(patch)} /> : null}
      {field ? <InputSheet open={fieldSheet.open} onClose={fieldSheet.close} onGone={fieldSheet.gone} title={fieldTitle[field]}
        hint={field === 'month_cap_usd' ? m.dream_month_cap_hint() : field === 'api_key' ? m.dream_key_hint() : undefined}
        value={fieldValue[field]} placeholder={field === 'api_key' ? config.api_key || undefined : field === 'hour' ? '01:00' : undefined}
        secure={field === 'api_key'} keyboardType={field === 'hour' ? 'numbers-and-punctuation' : field === 'api_key' ? 'default' : 'decimal-pad'}
        onSave={(text) => save(field, text)} /> : null}
    </Section>
  );
}

const styles = StyleSheet.create((theme) => ({
  gap: { marginTop: theme.base.space[2] },
  barBox: { paddingLeft: theme.base.space[10] + theme.base.space[3] + theme.base.space[0.5], paddingRight: theme.base.space[3], paddingBottom: theme.base.space[3] },
  track: { height: 6, borderRadius: theme.base.radius.xs, overflow: 'hidden' },
  fill: { height: '100%', borderRadius: theme.base.radius.xs },
}));
