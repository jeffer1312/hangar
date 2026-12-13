import { useCallback, useRef, useState } from 'react';
import { useFocusEffect } from 'expo-router';
import { getCodexAccountsForServer, listClaudeConfigsForServer, memoryScope, memorySettings, memorySummaryChoices,
  type MemoryConfig, type Server, type SummaryMode } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { PickerRow, PlainRow, SwitchRow, TapRow } from '../dream/rows';
import { Notes } from './Notes';

export function PrivateMemory({onChanged}: {onChanged: () => Promise<void>}) {
  const server = useServers(s => s.active());
  if (!server || server.invite || server.disabled || server.removed || server.ephemeral) return null;
  return <Controls key={server.id} server={server} onChanged={onChanged} />;
}

type Catalog = { choices: ReturnType<typeof memorySummaryChoices>; failed: boolean };

function Controls({server,onChanged}: {server: Server; onChanged: () => Promise<void>}) {
  const [state, setState] = useState<{server: Server; config: MemoryConfig}>();
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [catalog, setCatalog] = useState<Catalog>();
  const [showNotes, setShowNotes] = useState(false);
  const seq = useRef(0);
  const config = state?.server === server ? state.config : undefined;

  const request = useCallback(async (patch?: {enabled: boolean; summary?: SummaryMode; api_id?: string}) => {
    const id = ++seq.current;
    setError(undefined);
    setBusy(true);
    try {
      const config = await memorySettings(server, patch);
      if (id !== seq.current) return;
      setState({server, config});
      if (!config.enabled) setShowNotes(false);
      if (patch && !patch.summary) void onChanged();
      const [claude, codex] = await Promise.allSettled([listClaudeConfigsForServer(server),getCodexAccountsForServer(server)]);
      if (id !== seq.current) return;
      const choices = memorySummaryChoices(config, claude.status === 'fulfilled' ? claude.value : [],
        codex.status === 'fulfilled' ? codex.value : []);
      setCatalog({ choices, failed: claude.status === 'rejected' || codex.status === 'rejected' });
    } catch (failure) {
      if (id !== seq.current) return;
      const status = (failure as {status?: number})?.status;
      setState(undefined);
      setError(status === 404 || status === 405 ? m.memory_beta_old() : m.memory_beta_failed());
    } finally {
      if (id === seq.current) setBusy(false);
    }
  }, [server,onChanged]);

  useFocusEffect(useCallback(() => {
    void request();
    return () => {
      ++seq.current;
      setState(undefined);
      setCatalog(undefined);
      setShowNotes(false);
    };
  }, [request]));

  if (error) return <MachineGroup>
    <PlainRow title={m.memory_beta_mobile()} error={error} />
    <MachineRow title={m.lista_tentar_novamente()} action onPress={() => void request()} />
  </MachineGroup>;
  if (!config) return <MachineGroup><PlainRow title={m.memory_beta_mobile()} description={m.comum_carregando()} /></MachineGroup>;

  const choices = catalog?.choices ?? [];
  const chosen = choices.findIndex(({mode}) => typeof mode === 'string' ? mode === config.summary
    : typeof config.summary === 'object' && mode.account.provider === config.summary.account.provider && mode.account.account === config.summary.account.account);
  return <>
    <MachineGroup>
      <SwitchRow title={m.memory_beta_mobile()} value={config.enabled} description={m.memory_beta_server({server:server.label})}
        onChange={enabled => void request({enabled})} disabled={busy} />
      <PickerRow title={m.memory_beta_summary()} description={config.summary === 'api' && config.api_label
        ? `${config.api_label}\n${m.memory_beta_cost()}` : m.memory_beta_cost()} disabled={busy || !catalog}
        value={config.summary === 'api' && chosen >= 0 ? m.memory_beta_api()
          : choices[chosen]?.label ?? (catalog ? m.native_claude_provider_unavailable() : m.comum_carregando())}
        options={choices.map(({label}, i) => ({id:String(i),title:label,selected:i===chosen}))}
        error={catalog?.failed ? m.memory_beta_catalog_error() : undefined}
        onPick={id => {
          const option = choices[Number(id)];
          if (option) void request({enabled:config.enabled, summary:option.mode, api_id:option.api_id});
        }} />
      <MachineRow title={m.memory_beta_search()} value={m.memory_beta_local()} />
    </MachineGroup>
    <MachineHelp>{m.memory_beta_hint()}</MachineHelp>
    {config.enabled ? <>
      <MachineGroup><TapRow title={m.memory_beta_notes()} description={m.memory_beta_review()} disabled={busy}
        onPress={() => setShowNotes(value => !value)} /></MachineGroup>
      {showNotes ? <Project key={config.generation} server={server}/> : null}
    </> : null}
  </>;
}

function Project({server}: {server: Server}) {
  const bucket = useSessions(s => s.byServer.find(b => b.server.id === server.id));
  const [chosen, setChosen] = useState<string>();
  if (!bucket || bucket.error) return <MachineHelp>{m.memory_beta_load_error()}</MachineHelp>;
  if (!bucket.loaded) return <MachineHelp>{m.comum_carregando()}</MachineHelp>;
  const sessions = bucket.sessions.flatMap(row => {
    const scope = memoryScope(server, row);
    return scope ? [{id:JSON.stringify([scope.session, scope.lifecycle_id]), scope}] : [];
  });
  if (!sessions.length) return <MachineHelp>{m.memory_beta_no_session()}</MachineHelp>;
  const selected = sessions.find(item => item.id === chosen);
  return <>
    <MachineGroup>
      <PickerRow title={m.memory_beta_select()} value={selected?.scope.session ?? '—'} description={selected ? undefined : m.memory_beta_pick()}
        options={sessions.map(({scope,id}) => ({id,title:scope.session,selected:id===chosen}))} onPick={setChosen} />
    </MachineGroup>
    {selected ? <Notes key={selected.id} server={server} scope={selected.scope} /> : null}
  </>;
}
