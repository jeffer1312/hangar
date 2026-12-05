import { useEffect, useState } from 'react';
import { getVisualSettings, setVisualSettings, type Server } from '@hangar/core';
import { Notice, useMachineAction } from './parts';
import { MachineGroup, MachineRow } from './MachineRows';
import * as m from '../../paraglide/messages';

const missingRoute = (e: unknown) => (e as { status?: unknown } | null)?.status === 404;

// Interruptor geral dos prints de antes e depois desta máquina; cada conversa pode mudar o dela na aba Revisão.
export function VisualSetting({ server }: { server: Server }) {
  // `undefined` = ainda sem leitura boa; `null` = servidor sem a rota.
  const [on, setOn] = useState<boolean | null | undefined>(undefined);
  const read = useMachineAction();
  const save = useMachineAction();
  const load = () => read.run(async () => {
    try { return (await getVisualSettings(server)).enabled; } catch (e) { if (missingRoute(e)) return null; throw e; }
  }, setOn);
  useEffect(() => { if (!server.invite) void load(); }, [server.id, server.baseUrl, server.token]);
  // Rota só do dono.
  if (on === null || server.invite) return null;
  const value = save.busy ? m.native_server_saving() : on === undefined ? read.error ? undefined : m.native_server_loading()
    : on ? m.native_status_on() : m.native_status_off();
  return <>
    <MachineGroup>
      <MachineRow title={m.visual_settings_title()} description={m.visual_settings_hint()} value={value}
        checked={on === undefined || save.busy ? 'mixed' : on} disabled={on === undefined || read.busy || save.busy}
        onPress={() => { if (on !== undefined) void save.run(async () => (await setVisualSettings(server, !on)).enabled, setOn); }} />
      {read.error ? <MachineRow title={m.mobile_machines_retry()} action onPress={load} disabled={read.busy} /> : null}
    </MachineGroup>
    <Notice text={read.error || save.error} error />
  </>;
}
