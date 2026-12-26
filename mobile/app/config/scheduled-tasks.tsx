import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Alert, RefreshControl } from 'react-native';
import { Stack, useLocalSearchParams, useRouter } from 'expo-router';
import { useShallow } from 'zustand/react/shallow';
import { createScheduledTask, rotateTaskWebhook, deleteScheduledTask, deleteUnreadableTask, getScheduledTasks, machineLabel, reuseUnchangedTasks, runScheduledTask, serverColor, setScheduledTaskEnabled, tagHex, updateScheduledTask,
  type SavedScheduledTask, type ScheduledTask, type ScheduledTaskInput, type ScheduledTasksList, type Server, type UnreadableTask, type WebhookCredentials } from '@hangar/core';
import { Pagina } from '../../src/features/config/Pagina';
import { Segmented } from '../../src/features/config/Segmented';
import { InfoNotice } from '../../src/features/config/InfoNotice';
import { MachineGroup, MachineHelp, MachineRow } from '../../src/features/machines/MachineRows';
import { Notice } from '../../src/features/machines/parts';
import { SettingRow } from '../../src/features/create/SettingRow';
import { TaskRow, UnreadableTaskRow, type TaskMachine } from '../../src/features/scheduledTasks/TaskRow';
import { TaskEditor } from '../../src/features/scheduledTasks/TaskEditor';
import { WebhookCredentialsPage, WebhookDeliveriesPage } from '../../src/features/scheduledTasks/WebhookPages';
import { capabilityText } from '../../src/features/scheduledTasks/webhookText';
import { scheduledError } from '../../src/features/scheduledTasks/errors';
import { MACHINE_ICON_NAME } from '../../src/features/tags/tagVisuals';
import { TourAnchor } from '../../src/features/tour/TourAnchor';
import { newId } from '../../src/net/deviceIdentity';
import { ownServers, useServers } from '../../src/stores/servers';
import { isDemoUrl } from '../../src/net/demo';
import { useSessions } from '../../src/stores/sessions';
import { haptic } from '../../src/ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

type Filter = 'all' | 'on' | 'off';
// `requestId` vale para toda a vida do editor de criação: a nova tentativa após resposta perdida não duplica.
type Editing = { task?: ScheduledTask; serverId: string; requestId?: string };
// As credenciais ficam só na memória desta tela: o servidor não as repete.
type WebhookView = { serverId: string; task: ScheduledTask; credentials?: WebhookCredentials };
// Cada máquina responde sozinha; o erro de leitura conserva a última lista para um editor aberto não perder o servidor.
// `offline`: a máquina não respondeu; com status HTTP ela respondeu e recusou.
type Slot = { data: ScheduledTasksList | null; error: string; offline: boolean; loading: boolean; clockOffset: number };
const EMPTY: Slot = { data: null, error: '', offline: false, loading: false, clockOffset: 0 };
const ALL = 'all';

export default function ScheduledTasks() {
  const router = useRouter();
  const params = useLocalSearchParams<{ server?: string }>();
  const all = useServers((s) => s.servers);
  const activeId = useServers((s) => s.activeId);
  // A lista junta as máquinas do dono aqui no app; o servidor não federa tarefas.
  // A demonstração não tem tarefas: entraria como máquina que não responde.
  const servers = useMemo(() => ownServers(all).filter((s) => !s.disabled && !isDemoUrl(`${s.baseUrl}/`)), [all]);
  const tags = useSessions(useShallow((st) => servers.map((sv) => st.tags?.[sv.id] ?? null)));
  const machines = useMemo(() => new Map<string, TaskMachine>(servers.map((sv, i) => [sv.id, {
    id: sv.id, label: machineLabel(sv, tags[i]), color: tagHex(tags[i]?.machine?.color) ?? serverColor(sv.id),
    icon: tags[i]?.machine ? MACHINE_ICON_NAME[tags[i]!.machine!.icon] : 'Monitor',
  }])), [servers, tags]);
  const [slots, setSlots] = useState<Record<string, Slot>>({});
  const generations = useRef<Record<string, number>>({});
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const operation = useRef(false);
  const [filter, setFilter] = useState<Filter>('all');
  const [machineFilter, setMachineFilter] = useState(params.server ?? ALL);
  const [editor, setEditor] = useState<Editing | null>(null);
  const [webhookView, setWebhookView] = useState<WebhookView | null>(null);
  const [notice, setNotice] = useState('');
  const install = useCallback((id: string, value: ScheduledTasksList) => setSlots((p) => ({ ...p, [id]: {
    data: { ...value, tasks: reuseUnchangedTasks(p[id]?.data?.tasks, value.tasks) }, error: '', offline: false, loading: false, clockOffset: Date.parse(value.server_time) - Date.now(),
  } })), []);
  const load = useCallback(async (server: Server) => {
    const current = (generations.current[server.id] ?? 0) + 1;
    generations.current[server.id] = current;
    setSlots((p) => ({ ...p, [server.id]: { ...(p[server.id] ?? EMPTY), loading: true, error: '', offline: false } }));
    try { const value = await getScheduledTasks(server); if (generations.current[server.id] === current) install(server.id, value); }
    catch (e) { if (generations.current[server.id] === current) setSlots((p) => ({ ...p, [server.id]: { ...(p[server.id] ?? EMPTY), loading: false, error: scheduledError(e), offline: (e as { status?: number } | null)?.status === undefined } })); }
  }, [install]);
  const serversRef = useRef(servers);
  serversRef.current = servers;
  const loadAll = useCallback(() => { for (const server of serversRef.current) void load(server); }, [load]);
  // Só máquina que entra ou sai relê tudo: troca de rota ou rótulo não pede as tarefas de novo.
  const serverIds = servers.map((s) => s.id).join();
  useEffect(() => { loadAll(); }, [serverIds, loadAll]);
  const byId = useCallback((id: string) => servers.find((s) => s.id === id), [servers]);
  const act = useCallback(async (serverId: string, action: (server: Server) => Promise<unknown>, success?: string) => {
    const server = byId(serverId);
    if (!server || operation.current) return;
    operation.current = true; setBusy(true); setError(''); setNotice('');
    try { await action(server); if (success) setNotice(success); haptic.success(); await load(server); }
    catch (e) { setError(scheduledError(e)); haptic.error(); }
    finally { operation.current = false; setBusy(false); }
  }, [byId, load]);
  const editTask = useCallback((task: ScheduledTask, serverId: string) => setEditor({ task, serverId }), []);
  const runTask = useCallback((task: ScheduledTask, serverId: string) => void act(serverId, (s) => runScheduledTask(s, task.id), m.scheduled_run_started()), [act]);
  const toggleTask = useCallback((task: ScheduledTask, serverId: string) => void act(serverId, (s) => setScheduledTaskEnabled(s, task.id, task.revision, !task.enabled)), [act]);
  const confirmDelete = useCallback((serverId: string, remove: (server: Server) => Promise<unknown>) => Alert.alert(m.scheduled_delete_title(), m.scheduled_delete_body(), [
    { text: m.scheduled_keep(), style: 'cancel' },
    { text: m.scheduled_confirm_delete(), style: 'destructive', onPress: () => void act(serverId, remove, m.scheduled_deleted()) },
  ]), [act]);
  const removeTask = useCallback((task: ScheduledTask, serverId: string) => confirmDelete(serverId, (s) => deleteScheduledTask(s, task.id, task.revision)), [confirmDelete]);
  const removeUnreadable = useCallback((row: UnreadableTask, serverId: string) => confirmDelete(serverId, (s) => deleteUnreadableTask(s, row.id)), [confirmDelete]);
  const openSession = useCallback((serverId: string, name: string) => router.push(`/s/${encodeURIComponent(serverId)}/${encodeURIComponent(name)}` as never), [router]);
  const openTask = useCallback((task: ScheduledTask, serverId: string) => { if (task.last_session) openSession(serverId, task.last_session); }, [openSession]);
  const showDeliveries = useCallback((task: ScheduledTask, serverId: string) => setWebhookView({ task, serverId }), []);
  const askRotate = useCallback((task: ScheduledTask, serverId: string, why: string) => Alert.alert(m.scheduled_webhook_rotate_title(), why, [
    { text: m.scheduled_cancel(), style: 'cancel' },
    { text: m.scheduled_webhook_rotate_confirm(), style: 'destructive', onPress: () => void act(serverId, async (s) => {
      const { credentials } = await rotateTaskWebhook(s, task.id);
      setWebhookView({ task, serverId, credentials });
    }) },
  ]), [act]);
  const rotateTask = useCallback((task: ScheduledTask, serverId: string) => askRotate(task, serverId, m.scheduled_webhook_rotate_body()), [askRotate]);
  if (!servers.length) return <Pagina><Stack.Screen options={{ title: m.scheduled_title() }} /><InfoNotice text={m.scheduled_load_failed()} /></Pagina>;

  const webhookServer = webhookView ? byId(webhookView.serverId) : undefined;
  if (webhookView && webhookServer) {
    const { task, credentials } = webhookView;
    const onSession = (name: string) => { if (credentials) setWebhookView(null); openSession(webhookServer.id, name); };
    return credentials ? <WebhookCredentialsPage server={webhookServer} task={task} credentials={credentials} onDone={() => setWebhookView(null)} onSession={onSession} />
      : <WebhookDeliveriesPage server={webhookServer} task={task} timezone={slots[webhookServer.id]?.data?.timezone ?? 'UTC'} onClose={() => setWebhookView(null)} onSession={onSession} />;
  }

  const editorServer = editor ? byId(editor.serverId) : undefined;
  const editorData = editor ? slots[editor.serverId]?.data : null;
  if (editor && editorServer && editorData) {
    // A resposta que chega depois de trocar de editor não mexe no que está aberto agora.
    const save = async (input: ScheduledTaskInput) => {
      const opened = editor;
      let saved: SavedScheduledTask;
      if (opened.task) {
        // Destino que a pessoa não mexeu fica fora: o servidor mantém o que a execução seguiu.
        const { target, ...rest } = input;
        saved = await updateScheduledTask(editorServer, opened.task.id, opened.task.revision, target === opened.task.target ? rest : input);
      }
      else saved = await createScheduledTask(editorServer, { ...input, request_id: opened.requestId });
      const { credentials, ...task } = saved;
      if (credentials) setWebhookView({ serverId: editorServer.id, task, credentials });
      // A repetição de um pedido cuja resposta se perdeu traz a tarefa sem elas.
      else if (!opened.task && task.schedule.kind === 'webhook') askRotate(task, editorServer.id, m.scheduled_webhook_credentials_lost());
      setEditor((cur) => (cur === opened ? null : cur)); setNotice(opened.task ? m.scheduled_saved() : m.scheduled_created()); void load(editorServer);
    };
    const reload = async () => {
      const opened = editor;
      const fresh = await getScheduledTasks(editorServer);
      // Leitura da lista ainda em voo é mais velha que esta: não cobre o que o editor acabou de ler.
      generations.current[editorServer.id] = (generations.current[editorServer.id] ?? 0) + 1;
      install(editorServer.id, fresh);
      const task = fresh.tasks.find((t) => t.id === opened.task?.id);
      setEditor((cur) => (cur === opened ? (task ? { task, serverId: opened.serverId } : null) : cur));
    };
    return <TaskEditor key={editor.task ? `${editor.serverId}:${editor.task.id}:${editor.task.revision}` : 'new'} server={editorServer} timezone={editorData.timezone}
      clockOffset={slots[editor.serverId]?.clockOffset ?? 0} task={editor.task} onSave={save} onClose={() => setEditor(null)} onReload={reload}
      webhooks={editorData.webhook}
      machines={servers.map((s) => ({ id: s.id, label: machines.get(s.id)?.label ?? s.label, disabled: !slots[s.id]?.data }))}
      onMachine={editor.task ? undefined : (serverId) => setEditor((cur) => (cur && !cur.task ? { ...cur, serverId } : cur))} />;
  }

  const shown = machineFilter !== ALL && byId(machineFilter) ? servers.filter((s) => s.id === machineFilter) : servers;
  const entries = shown.map((s) => ({ server: s, slot: slots[s.id] ?? EMPTY }));
  const ready = entries.filter(({ slot }) => slot.data && !slot.error);
  const failed = entries.filter(({ slot }) => slot.error);
  const loading = shown.some((s) => slots[s.id]?.loading);
  const zones = [...new Set(ready.map(({ slot }) => slot.data!.timezone))];
  const rows = ready.flatMap(({ server, slot }) => slot.data!.tasks
    .filter((task) => filter === 'all' || (filter === 'on' ? task.enabled : !task.enabled))
    .map((task) => ({ server, task, timezone: slot.data!.timezone })));
  // Não se sabe se a ilegível está ativa ou pausada: só entra em "Todas".
  const unreadable = filter === 'all' ? ready.flatMap(({ server, slot }) => (slot.data!.unreadable ?? []).map((row) => ({ server, row }))) : [];
  // Tarefa nova nasce na máquina do filtro, senão na ativa, senão na primeira que respondeu.
  const newOn = [machineFilter, activeId, ...servers.map((s) => s.id)].find((id) => id && byId(id) && slots[id]?.data);
  const label = (s: Server) => machines.get(s.id)?.label ?? s.label;
  return <Pagina refreshControl={<RefreshControl refreshing={loading && ready.length > 0} onRefresh={loadAll} />}>
    <Stack.Screen options={{ title: m.scheduled_title() }} />
    <MachineHelp>{m.scheduled_intro()}</MachineHelp>
    {servers.length > 1 ? <TourAnchor id="scheduled-machines"><MachineGroup><SettingRow icon="Server" label={m.scheduled_server()} value={shown.length === 1 ? label(shown[0]) : m.scheduled_all_machines()} disabled={busy}
      actions={[{ id: ALL, title: m.scheduled_all_machines(), state: shown.length > 1 ? 'on' as const : 'off' as const },
        ...servers.map((s) => ({ id: s.id, title: label(s), state: shown.length === 1 && shown[0].id === s.id ? 'on' as const : 'off' as const }))]}
      onAction={setMachineFilter} /></MachineGroup></TourAnchor> : null}
    {zones.length === 1 ? <MachineHelp>{m.scheduled_timezone({ timezone: zones[0] })}</MachineHelp> : null}
    {ready.filter(({ slot }) => slot.data!.automatic === false).map(({ server }) =>
      <Notice key={`auto:${server.id}`} text={servers.length > 1 ? `${label(server)}: ${m.scheduled_automatic_off()}` : m.scheduled_automatic_off()} error />)}
    {ready.filter(({ slot }) => slot.data!.webhook?.available === false && slot.data!.automatic !== false && slot.data!.tasks.some((task) => task.schedule.kind === 'webhook')).map(({ server, slot }) =>
      <Notice key={`webhook:${server.id}`} text={`${label(server)}: ${capabilityText(slot.data!.webhook!.reason)}`} error />)}
    <TourAnchor id="scheduled-new"><MachineGroup><MachineRow title={m.scheduled_new()} action disabled={!newOn || busy} onPress={() => { if (newOn) { setNotice(''); setEditor({ serverId: newOn, requestId: newId() }); } }} /></MachineGroup></TourAnchor>
    <Segmented<Filter> label={m.scheduled_title()} value={filter} minHeight={44} onChange={setFilter} options={[
      { v: 'all', label: m.scheduled_all() }, { v: 'on', label: m.scheduled_active() }, { v: 'off', label: m.scheduled_paused() },
    ]} />
    {notice ? <Notice text={notice} /> : null}
    {error ? <Notice text={error} error /> : null}
    {failed.map(({ server, slot }) => <Fragment key={`off:${server.id}`}>
      <Notice text={slot.offline ? m.scheduled_machine_offline({ machine: label(server) }) : label(server)} error />
      <MachineGroup><MachineRow title={m.scheduled_retry()} description={slot.error} action disabled={busy || slot.loading} onPress={() => void load(server)} /></MachineGroup>
    </Fragment>)}
    {loading && !ready.length && !failed.length ? <InfoNotice text={m.scheduled_loading()} />
      : ready.length && !rows.length && !unreadable.length ? <InfoNotice text={`${m.scheduled_empty()} · ${m.scheduled_empty_hint()}`} /> : null}
    {rows.length || unreadable.length ? <MachineGroup>{rows.map(({ server, task, timezone }) => <TaskRow key={`${server.id}:${task.id}`} task={task} timezone={timezone}
      machine={machines.get(server.id)} disabled={busy} onEdit={editTask} onRun={runTask} onDelete={removeTask} onToggle={toggleTask} onOpen={openTask} onDeliveries={showDeliveries} onRotate={rotateTask} />)}
      {unreadable.map(({ server, row }) => <UnreadableTaskRow key={`${server.id}:${row.id}`} row={row} machine={machines.get(server.id)} disabled={busy} onDelete={removeUnreadable} />)}</MachineGroup> : null}
    <MachineHelp>{m.scheduled_runs_closed()}</MachineHelp>
  </Pagina>;
}
