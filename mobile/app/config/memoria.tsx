import { useState } from 'react';
import { RefreshControl } from 'react-native';
import { Stack, useRouter } from 'expo-router';
import { dismissDreamSuggestion, dreamErrorText, dreamFactsText, dreamLastText, dreamMonthText, dreamRowState, parseDreamCap, putDreamConfig, startDream,
  validDreamHour, type DreamConfigPatch } from '@hangar/core';
import { PrivateMemory } from '../../src/features/privateMemory/PrivateMemory';
import { ApiKeyPickerRow } from '../../src/features/apiKeys/ApiKeyPickerRow';
import { ProgressCard } from '../../src/features/dream/ProgressCard';
import { Pagina } from '../../src/features/config/Pagina';
import { InfoNotice } from '../../src/features/config/InfoNotice';
import { SectionCard } from '../../src/features/config/SectionCard';
import { MachineGroup, MachineHelp, MachineRow } from '../../src/features/machines/MachineRows';
import { Notice } from '../../src/features/machines/parts';
import { ActionRow, FieldRow, PickerRow, SwitchRow, TapRow } from '../../src/features/dream/rows';
import { useDream } from '../../src/features/dream/useDream';
import { toast } from '../../src/ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';

export default function Memoria() {
  const router = useRouter();
  const d = useDream();
  const [showDream, setShowDream] = useState(false);
  const [dreamBound, setDreamBound] = useState(false);
  const { config, status, dreamer, servers, configs, busy } = d;
  // Servidores que não gravaram a última escolha de máquina: a escolha vale em todos.
  const [unconfirmed, setUnconfirmed] = useState<string[]>([]);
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
  const cap = (text: string, field: 'project_cap_usd' | 'month_cap_usd') => {
    const value = parseDreamCap(text);
    // Só o teto do mês aceita vazio (sem teto).
    if (value === undefined || (value === null && field === 'project_cap_usd')) { toast.erro(m.dream_invalid_cap()); return false; }
    return put(value !== null && field === 'project_cap_usd' ? { project_cap_usd: value } : { month_cap_usd: value });
  };
  // Máquina cuja configuração não veio: o motivo, para não parecer que ela só não tem sonho.
  const unreachable = servers.filter((s) => d.failures[s.id]).map((s) => `${s.label}: ${d.failures[s.id]}`);

  return <Pagina refreshControl={<RefreshControl refreshing={d.refreshing} onRefresh={() => void d.refresh()} />}>
    <Stack.Screen options={{ title: m.dream_title() }} />
    <PrivateMemory onChanged={d.reload} />
    <MachineGroup><MachineRow title={m.memory_beta_dream()} description={m.memory_beta_dream_hint()} expanded={showDream}
      onPress={() => setShowDream(value => !value)} /></MachineGroup>
    {showDream || d.progress || d.finished ? <>
    <MachineHelp>{status?.private_memory ? m.memory_beta_dream_lead() : m.dream_lead()}</MachineHelp>
    {d.error ? <><Notice text={d.error} error /><MachineGroup>
      <MachineRow title={m.lista_tentar_novamente()} action disabled={d.loading} onPress={() => void d.reload()} />
    </MachineGroup></> : null}
    {!status && d.loading ? <InfoNotice text={m.comum_carregando()} /> : null}
    {config && status ? <>
      <MachineGroup>
        <SwitchRow title={m.dream_enabled()} description={status.private_memory ? m.memory_beta_dream_enabled() : m.dream_enabled_hint()} value={config.enabled} disabled={busy} onChange={(enabled) => void put({ enabled })} />
        {!status.private_memory ? <SwitchRow title={m.dream_user_memory()} description={m.dream_user_memory_hint()} value={config.user_memory} disabled={busy}
          onChange={(user_memory) => void put({ user_memory })} /> : null}
        <PickerRow title={m.dream_machine()} description={status.private_memory ? m.memory_beta_dream_machine() : m.dream_machine_hint()} disabled={busy}
          value={config.machine ? d.labelOf(config.machine) : '—'} error={[...unconfirmed, ...unreachable].join('\n') || undefined}
          options={servers.map((s) => ({ id: s.id, title: s.label, selected: !!config.machine && configs[s.id]?.this_machine === config.machine, disabled: !configs[s.id] }))}
          onPick={chooseMachine} />
        <ApiKeyPickerRow server={dreamer} feature="memory_dream" title={m.dream_key()} description={m.dream_key_hint()}
          disabled={busy} onBoundChange={setDreamBound} onChanged={() => void d.reload()} />
        {!dreamBound ? <FieldRow key={config.api_key} title={m.dream_key()} description={m.dream_key_hint()} value="" placeholder={config.api_key || '—'} secureTextEntry
          disabled={busy} onCommit={(text) => (text.trim() ? put({ api_key: text.trim() }) : true)} /> : null}
        <FieldRow title={m.dream_hour()} value={config.hour} keyboardType="numbers-and-punctuation" disabled={busy}
          onCommit={(text) => { if (!validDreamHour(text.trim())) { toast.erro(m.dream_invalid_hour()); return false; } return put({ hour: text.trim() }); }} />
        <FieldRow title={m.dream_project_cap()} description={status.private_memory ? m.memory_beta_dream_cap() : m.dream_project_cap_hint()} value={String(config.project_cap_usd)} keyboardType="decimal-pad"
          disabled={busy} onCommit={(text) => cap(text, 'project_cap_usd')} />
        <FieldRow title={m.dream_month_cap()} description={m.dream_month_cap_hint()} value={config.month_cap_usd === null ? '' : String(config.month_cap_usd)}
          keyboardType="decimal-pad" disabled={busy} onCommit={(text) => cap(text, 'month_cap_usd')} />
        <MachineRow title={m.dream_month_spent()} description={dreamMonthText(status.month, config.month_cap_usd)} />
      </MachineGroup>
      {d.progress || d.finished ? <ProgressCard live={d.progress} finished={d.finished} busy={busy} onStop={d.stop}
        nextHour={config.enabled ? config.hour : null}
        onChanges={(run) => router.push({ pathname: '/config/memoria-run', params: { run } } as never)}
        onRetry={() => { if (dreamer) void d.act(() => startDream(dreamer)); }} /> : null}
      {/* Rodada acabada continua oferecendo outra; só some enquanto uma está no ar. */}
      {d.progress ? null : <MachineGroup>
        <MachineRow title={status.running ? m.dream_running() : m.dream_run_now()} action disabled={busy || !!status.running || !dreamer}
          onPress={() => { if (dreamer) void d.act(() => startDream(dreamer)); }} />
      </MachineGroup>}
      {status.projects.length ? <SectionCard icon="Folder" title={m.dream_projects()}>
        {status.projects.map((p) => {
          // Com a rodada no ar (ou recém-acabada), a linha diz o que o sonho está fazendo com o projeto.
          const row = dreamRowState(d.progress ?? d.finished, p.id);
          return <TapRow key={p.id} title={p.name}
            description={dreamFactsText(p.machines.map(d.labelOf).join(', '), p.new_sessions, p.id)}
            status={row?.tone === 'error' ? undefined : { text: row?.text ?? dreamLastText(p.last_dream_at, p.last_cost_usd), active: row?.tone === 'active' }}
            error={row?.tone === 'error' ? row.text : !row && p.last_error ? dreamErrorText(p.last_error) : undefined}
            onPress={() => router.push({ pathname: '/config/memoria-project', params: { id: p.id } } as never)} />;
        })}
      </SectionCard> : <InfoNotice text={status.private_memory ? m.memory_beta_dream_empty() : m.dream_projects_empty()} />}
      {status.suggestions.length ? <SectionCard icon="FileText" title={m.dream_suggestions()} subtitle={m.dream_suggestions_hint()}>
        {status.suggestions.map((s, index) => <ActionRow key={`${index}:${s.text}`} title={s.text}
          description={s.conflicts_with ? m.dream_suggestion_conflict({ line: s.conflicts_with }) : undefined}
          action={m.dream_dismiss()} disabled={busy || !dreamer} onAction={() => { if (dreamer) void d.act(() => dismissDreamSuggestion(dreamer, index)); }} />)}
      </SectionCard> : null}
    </> : null}
    </> : null}
  </Pagina>;
}
