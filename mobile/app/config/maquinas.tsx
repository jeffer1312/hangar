import { useCallback, useContext, useEffect, useMemo, useState } from 'react';
import { Stack, useIsFocused, useRouter } from 'expo-router';
import { machineSendCount, type Server } from '@hangar/core';
import { Pagina } from '../../src/features/config/Pagina';
import { InfoNotice } from '../../src/features/config/InfoNotice';
import { keptClear, keptGet, keptKey, useKept } from '../../src/features/config/keptState';
import { ownServers, useServers } from '../../src/stores/servers';
import { useSessions } from '../../src/stores/sessions';
import { listedRows } from '../../src/features/bench/listedSessions';
import { PairAcceptSheet, type PairAcceptTarget } from '../../src/features/pair/PairAcceptSheet';
import { MachineGroup, MachineListRow, MachineRow, routeLabel } from '../../src/features/machines/MachineRows';
import { AddMachineSheet, addMachineKey } from '../../src/features/machines/AddMachineSheet';
import { UpdateAllMachines } from '../../src/features/machines/UpdateAllMachines';
import { ConnectRecovery } from '../../src/features/connect/ConnectMachines';
import { useDecisionRun } from '../../src/features/mainMachine/Decide';
import { MachineDifferences, MachineStateRow, machinePill, machineStateText, useJustEqual, useMainMachineOverview } from '../../src/features/mainMachine/Differences';
import { forgetSent, useJustSent } from '../../src/features/mainMachine/sendStore';
import { useMachineIcons } from '../../src/features/mainMachine/MainMachineGate';
import { forgetDone, pageReadMs, useMainMachine, useMainMachineFollow } from '../../src/features/mainMachine/store';
import { TourAnchor } from '../../src/features/tour/TourAnchor';
import { WorkingMarkPaused } from '../../src/ui/WorkingMark';
import * as m from '@hangar/core/src/paraglide/messages';

export default function Maquinas() {
  const router = useRouter();
  const todos = useServers((s) => s.servers);
  // A entrada do par de fora não é máquina desta pessoa.
  const servers = useMemo(() => ownServers(todos), [todos]);
  const activeId = useServers((s) => s.activeId);
  const ready = useServers((s) => s.ready);
  const [aceite, setAceite] = useState<PairAcceptTarget | null>(null);
  // A folha de adicionar continua aberta ao voltar, com o que estava nela.
  const [adding, setAdding] = useKept<{ owner: Server | null } | null>(keptKey('machine-add', '', 'open'), null);
  // Adicionada, a próxima abertura começa limpa; sem terminar, o rascunho fica.
  const closeAdd = () => {
    const owner = keptGet<{ owner: Server | null } | null>(keptKey('machine-add', '', 'open'), null)?.owner ?? null;
    if (keptGet(addMachineKey(owner, 'added'), null)) keptClear(addMachineKey(owner, ''));
    setAdding(null);
  };
  const rows = useSessions((s) => listedRows(s.rows));
  const byServer = useSessions((s) => s.byServer);
  // A mesma lista alimenta os pontos de conexão e a escolha de sessão no par externo.
  useEffect(() => useSessions.getState().retain(), []);
  const alvo = aceite ? { ...aceite, sessions: rows.filter((r) => r.serverId === aceite.server.id) } : null;
  const active = servers.find((s) => s.id === activeId) ?? servers[0] ?? null;
  const parear = () => { if (active) setAceite({ server: active, name: null, sessions: [] }); };
  const away = useContext(WorkingMarkPaused);
  const watching = useIsFocused() && !away;
  const { progress } = useMainMachineOverview();
  const decided = useJustEqual();
  const sent = useJustSent();
  const equal = new Set([...decided, ...sent]);
  const reads = useMainMachine((s) => s.reads);
  const { since } = useDecisionRun();
  // Com a tela de decidir por cima, é ela que relê.
  const deciding = useMainMachine((s) => s.deciding !== null);
  useMainMachineFollow(watching && !deciding, pageReadMs(progress, since));
  useEffect(() => () => { forgetDone(); forgetSent(); }, []);
  const icons = useMachineIcons(useMemo(() => servers.map((s) => s.id), [servers]));
  const open = useCallback((id: string) => router.push({ pathname: '/config/maquina', params: { id } } as never), [router]);

  return (
    <Pagina>
      <Stack.Screen options={{ title: m.maquinas_titulo() }} />
      {!ready ? <InfoNotice text={m.native_server_loading()} /> : servers.length === 0 ? <InfoNotice text={m.maquinas_vazio()} /> : null}
      {servers.length > 0 ? (
        <TourAnchor id={progress.choice ? 'settings-main-machine' : null}><MachineGroup>
          {servers.map((s) => {
            const bucket = byServer.find((entry) => entry.server.id === s.id);
            const error = bucket?.error;
            const synced = progress.machines.find((machine) => machine.server === s.id);
            if (synced) {
              const missing = machineSendCount(reads, s.id);
              return <MachineStateRow key={s.id} id={s.id} name={s.label} icon={icons[s.id] ?? 'Monitor'} text={machineStateText(synced, missing)} {...machinePill(synced, equal, missing)}
                dot={error ? 'error' : bucket?.loaded ? 'success' : 'idle'} dotLabel={error ? m.mobile_machines_offline() : bucket?.loaded ? m.mobile_machines_connected() : undefined} onOpen={open} />;
            }
            return <MachineListRow
              key={s.id}
              id={s.id}
              title={s.label}
              value={error ? error === 'offline' ? m.mobile_machines_offline() : m.mobile_machines_connection_failed() : bucket?.loaded ? m.mobile_machines_connected() : undefined}
              valueTone={error ? 'error' : bucket?.loaded ? 'success' : undefined}
              description={bucket?.loaded && !error ? routeLabel(s) : undefined}
              onOpen={open}
            />;
          })}
        </MachineGroup></TourAnchor>
      ) : null}
      {progress.choice ? <MachineDifferences /> : null}
      <ConnectRecovery servers={servers} />
      <MachineGroup>
        <MachineRow title={m.sessao_adicionar_servidor()} action onPress={() => setAdding({ owner: active })} />
        {servers.length ? <MachineRow title={m.native_par_menu()} onPress={parear} /> : null}
        {ready ? <UpdateAllMachines servers={todos} /> : null}
      </MachineGroup>
      {adding ? <AddMachineSheet owner={adding.owner} onClose={closeAdd} onQr={() => { closeAdd(); router.push('/login' as never); }} /> : null}
      <PairAcceptSheet target={alvo} onClose={() => setAceite(null)} />
    </Pagina>
  );
}
