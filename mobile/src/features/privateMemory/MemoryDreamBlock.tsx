import { useState } from 'react';
import { View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import {
  dismissDreamSuggestion, dreamErrorText, dreamFactsText, dreamLastText, dreamRowState, intlLocale, memoryDayText, parseDreamCap, putDreamConfig,
  putDreamProjects, startDream, validDreamHour, type DreamConfigPatch, type DreamRunSummary,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../../ui/Toast';
import { Collapse, usePalette } from '../assistant/AssistantPageParts';
import { hhmm } from '../assistant/model';
import { ApiKeyPickerRow } from '../apiKeys/ApiKeyPickerRow';
import { ProgressCard } from '../dream/ProgressCard';
import type { useDream } from '../dream/useDream';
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
  const scopeSheet = useSheet<true>();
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
  const lastText = last
    ? m.mobile_memory_dream_last({ when: whenText(last.at),
      projects: last.projects === 1 ? m.mobile_memory_projects_one() : m.mobile_memory_projects_many({ n: last.projects }) })
    : status.last_round_at ? m.mobile_memory_dream_last_short({ when: whenText(Date.parse(status.last_round_at) / 1000) }) : m.mobile_memory_dream_never();
  const dreaming = status.projects.filter((x) => x.enabled).length;
  const supportsScope = typeof status.all_projects === 'boolean';
  const allProjects = status.all_projects === true;
  const setAllProjects = (enabled: boolean) => (dreamer ? d.act(() => putDreamProjects(dreamer, enabled)) : Promise.resolve(false));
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
        {supportsScope ? <Row title={m.mobile_memory_dream_scope()} chevron disabled={busy}
          right={<Value text={allProjects ? m.mobile_memory_dream_scope_all() : m.mobile_memory_dream_scope_choose()} />}
          onPress={() => scopeSheet.show(true)} /> : null}
        {status.projects.length ? <Row title={m.mobile_memory_dream_projects()} chevron
          right={<Value text={allProjects ? m.mobile_memory_dream_projects_all({ total: status.projects.length })
            : m.mobile_memory_dream_projects_count({ on: dreaming, total: status.projects.length })} />}
          onPress={() => setProjectsOpen((v) => !v)} /> : null}
      </Group>
      {status.projects.length ? <Collapse open={projectsOpen}>
        {supportsScope && !allProjects ? <Group style={styles.gap}>
          {dreaming < status.projects.length ? <Row title={m.mobile_memory_dream_select_all()} disabled={busy}
            right={<Value tone="link" text={m.mobile_memory_dream_projects_all({ total: status.projects.length })} />}
            onPress={() => void setAllProjects(true)} /> : null}
          {dreaming > 0 ? <Row title={m.mobile_memory_dream_clear_all()} disabled={busy}
            onPress={() => void setAllProjects(false)} /> : null}
        </Group> : null}
        <Group style={styles.gap}>
          {status.projects.map((x) => {
            // Com a rodada no ar (ou recém-acabada), a linha diz o que o sonho está fazendo com o projeto.
            const row = dreamRowState(d.progress ?? d.finished, x.id);
            const error = row?.tone === 'error' ? row.text : !row && x.last_error ? dreamErrorText(x.last_error) : '';
            return <Row key={x.id} title={x.name} chevron
              right={!allProjects ? <Value tone={x.enabled ? 'ok' : undefined} text={x.enabled ? m.mobile_memory_dream_project_on() : m.mobile_memory_dream_project_off()} /> : undefined}
              description={error || [dreamFactsText(x.machines.map(d.labelOf).join(', '), x.new_sessions, x.id),
                row?.text ?? dreamLastText(x.last_dream_at, x.last_cost_usd)].filter(Boolean).join('\n')}
              onPress={() => router.push({ pathname: '/config/memoria-project', params: { id: x.id } } as never)} />;
          })}
        </Group>
      </Collapse> : null}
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
      {scopeSheet.value ? <ChoiceSheet open={scopeSheet.open} onClose={scopeSheet.close} onGone={scopeSheet.gone} title={m.mobile_memory_dream_scope()}
        options={[
          { id: 'all', title: m.mobile_memory_dream_scope_all_title(), subtitle: m.mobile_memory_dream_scope_all_sub(), selected: allProjects },
          { id: 'choose', title: m.mobile_memory_dream_scope_choose_title(), subtitle: m.mobile_memory_dream_scope_choose_sub(), selected: !allProjects },
        ]}
        onPick={(id) => void put({ all_projects: id === 'all' })} /> : null}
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
