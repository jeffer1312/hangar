import { useCallback, useEffect, useRef, useState } from 'react';
import { Alert, RefreshControl } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { Stack, useIsFocused, useNavigation } from 'expo-router';
import { usePreventRemove } from 'expo-router/react-navigation';
import { createSessionForServer, getTaskDeliveries, sendInputForServer, type ScheduledTask, type Server, type WebhookCredentials, type WebhookDelivery } from '@hangar/core';
import { Pagina } from '../config/Pagina';
import { InfoNotice } from '../config/InfoNotice';
import { MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { SettingRow } from '../create/SettingRow';
import { HeaderBack } from '../../ui/glassHeader';
import { newId } from '../../net/deviceIdentity';
import { ensureAiConsent, hasAiConsent } from '../aiConsent/aiConsent';
import { scheduledError } from './errors';
import { taskTime } from './TaskRow';
import { deliveryText, eventsText } from './webhookText';
import * as m from '@hangar/core/src/paraglide/messages';

/** A sessão que vai cadastrar o webhook: a da tarefa ou uma nova na pasta dela. O segredo não passa por ela. */
async function askAgent(server: Server, task: ScheduledTask): Promise<string> {
  const prompt = m.scheduled_webhook_ask_agent_prompt({ name: task.name, id: task.id });
  if (task.target.kind === 'session') {
    await sendInputForServer(server, task.target.name, prompt);
    return task.target.name;
  }
  // Só de leitura não roda o comando que cadastra.
  const { code_mode: _code, read_only: _read, ...launch } = task.target.launch;
  return (await createSessionForServer(server, { ...launch, name: `webhook-${newId().slice(0, 6)}`, initial_prompt: prompt })).name;
}

/** O passo depois de criar ou trocar: as credenciais só existem aqui e somem com a tela. */
export function WebhookCredentialsPage({ server, task, credentials, onDone, onSession }: {
  server: Server; task: ScheduledTask; credentials: WebhookCredentials; onDone: () => void; onSession: (name: string) => void;
}) {
  const navigation = useNavigation();
  const [notice, setNotice] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const lock = useRef(false);
  const trigger = task.schedule.kind === 'webhook' ? task.schedule : null;
  const github = trigger?.source === 'github';
  const copy = async (text: string) => {
    setNotice(''); setError('');
    try { await Clipboard.setStringAsync(text); setNotice(m.scheduled_webhook_copied()); } catch (e) { setError(scheduledError(e)); }
  };
  const ask = async () => {
    if (lock.current || (!hasAiConsent() && !(await ensureAiConsent()))) return;
    lock.current = true; setBusy(true); setNotice(''); setError('');
    try { onSession(await askAgent(server, task)); } catch (e) { setError(scheduledError(e)); }
    finally { lock.current = false; setBusy(false); }
  };
  const { url, secret } = credentials;
  const leave = (go: () => void) => Alert.alert(m.scheduled_webhook_leave_title(), m.scheduled_webhook_leave_body(), [
    { text: m.scheduled_cancel(), style: 'cancel' }, { text: m.scheduled_webhook_leave_confirm(), style: 'destructive', onPress: go },
  ]);
  usePreventRemove(true, ({ data }) => leave(() => { onDone(); navigation.dispatch(data.action); }));
  return <Pagina>
    <Stack.Screen options={{ title: github ? m.scheduled_webhook_connect_github() : m.scheduled_webhook_connect_other(), headerLeft: () => <HeaderBack onPress={() => leave(onDone)} /> }} />
    <MachineHelp>{!url ? m.scheduled_webhook_secret_only_hint() : github ? m.scheduled_webhook_connect_github_hint() : m.scheduled_webhook_connect_other_hint()}</MachineHelp>
    <MachineGroup>
      {url ? <MachineRow title={m.scheduled_webhook_address()} description={url} /> : null}
      {url ? <MachineRow title={m.scheduled_webhook_copy_address()} action onPress={() => void copy(url)} /> : null}
      {secret ? <MachineRow title={m.scheduled_webhook_secret()} description={m.scheduled_webhook_secret_hint()} value="••••••••" /> : null}
      {secret ? <MachineRow title={m.scheduled_webhook_copy_secret()} action onPress={() => void copy(secret)} /> : null}
      {github ? <SettingRow icon="Bell" label={m.scheduled_webhook_event()} value={eventsText(trigger)} disabled /> : null}
    </MachineGroup>
    {github ? <MachineGroup><MachineRow title={m.scheduled_webhook_ask_agent()} description={m.scheduled_webhook_ask_agent_hint()} action disabled={busy} onPress={() => void ask()} /></MachineGroup> : null}
    {notice ? <Notice text={notice} /> : null}
    {error ? <Notice text={error} error /> : null}
    <MachineGroup><MachineRow title={m.scheduled_webhook_done()} disabled={busy} onPress={onDone} /></MachineGroup>
  </Pagina>;
}

export function WebhookDeliveriesPage({ server, task, timezone, onClose, onSession }: {
  server: Server; task: ScheduledTask; timezone: string; onClose: () => void; onSession: (name: string) => void;
}) {
  const [rows, setRows] = useState<WebhookDelivery[] | null>(null);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(true);
  const turn = useRef(0);
  const load = useCallback(async () => {
    const mine = ++turn.current;
    setLoading(true); setError('');
    try { const { deliveries } = await getTaskDeliveries(server, task.id); if (turn.current === mine) setRows(deliveries); }
    catch (e) { if (turn.current === mine) setError(scheduledError(e)); }
    finally { if (turn.current === mine) setLoading(false); }
  }, [server, task.id]);
  useEffect(() => { void load(); return () => { turn.current++; }; }, [load]);
  // Esta página é um estado da rota: o voltar do sistema leva à lista. Por baixo de uma conversa, não segura a saída dela.
  usePreventRemove(useIsFocused(), onClose);
  return <Pagina refreshControl={<RefreshControl refreshing={loading && !!rows} onRefresh={() => void load()} />}>
    <Stack.Screen options={{ title: m.scheduled_webhook_deliveries(), headerLeft: () => <HeaderBack onPress={onClose} /> }} />
    <MachineHelp>{`${task.name} · ${m.scheduled_webhook_deliveries_hint()}`}</MachineHelp>
    {error ? <><Notice text={error} error /><MachineGroup><MachineRow title={m.scheduled_retry()} action disabled={loading} onPress={() => void load()} /></MachineGroup></> : null}
    {!rows ? (loading ? <InfoNotice text={m.scheduled_webhook_deliveries_loading()} /> : null)
      : !rows.length ? <InfoNotice text={m.scheduled_webhook_deliveries_empty()} />
      : <MachineGroup>{rows.map((row) => <MachineRow key={row.id} title={deliveryText(row)} description={[taskTime(row.received_at, timezone), row.event].filter(Boolean).join(' · ')}
        accessibilityLabel={row.session ? `${m.scheduled_last_session()}: ${row.session}` : undefined} onPress={row.session ? () => onSession(row.session!) : undefined} />)}</MachineGroup>}
  </Pagina>;
}
