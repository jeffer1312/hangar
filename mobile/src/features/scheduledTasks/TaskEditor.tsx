import { useEffect, useRef, useState } from 'react';
import { Alert } from 'react-native';
import { Stack, useNavigation } from 'expo-router';
import { usePreventRemove } from 'expo-router/react-navigation';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { fetchSessionsForServer, getCodexAccountsForServer, getProvidersForServer, listClaudeConfigsForServer,
  getSessionDefaultsForServer, modelOptionsForServer, providerName, CREATE_SESSION_PROVIDERS, taskDateParts, taskDateToInstant, validateScheduledTask,
  type ConfigDirInfo, type CodexAccount, type ModelOption, type Provider, type ScheduledTask, type ScheduledTaskInput,
  type Server, type SessionInfo, type TaskLaunch, type TaskTarget, type TaskValidation, type TaskVisibility, type WebhookCapability, type WebhookTrigger, ciFailedTrigger } from '@hangar/core';
import { isUnlisted } from '../bench/listedSessions';
import { Pagina } from '../config/Pagina';
import { Segmented } from '../config/Segmented';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { SettingRow } from '../create/SettingRow';
import { CwdPicker } from '../create/CwdPicker';
import { HeaderBack } from '../../ui/glassHeader';
import { WeekdayChips } from './WeekdayChips';
import { WebhookFields } from './WebhookFields';
import { defaultPrompt } from './webhookText';
import { scheduledError } from './errors';
import * as m from '@hangar/core/src/paraglide/messages';
import { ensureAiConsent, hasAiConsent } from '../aiConsent/aiConsent';

const validations: Record<TaskValidation, () => string> = { name: m.scheduled_invalid_name, prompt: m.scheduled_invalid_prompt,
  days: m.scheduled_invalid_days, time: m.scheduled_invalid_time, interval: m.scheduled_invalid_interval,
  date: m.scheduled_invalid_date, folder: m.scheduled_invalid_folder, session: m.scheduled_select_session,
  conditions: m.scheduled_webhook_invalid_conditions, signature: m.scheduled_webhook_invalid_signature, coalesce: m.scheduled_webhook_invalid_join };

type Accounts = Array<{ id: string; label: string; disabled?: boolean }>;
type Machine = { id: string; label: string; disabled?: boolean };
/** `machines` e `onMachine`: só a tarefa nova escolhe a máquina; a existente fica na dela. */
export function TaskEditor({ server, timezone, task, onSave, onClose, onReload, clockOffset = 0, machines = [], onMachine, webhooks }: {
  server: Server; timezone: string; task?: ScheduledTask; onSave: (input: ScheduledTaskInput) => Promise<void>;
  onClose: () => void; onReload: () => Promise<void>; clockOffset?: number; machines?: Machine[]; onMachine?: (id: string) => void;
  /** Ausente: o servidor é anterior ao gatilho por webhook. */
  webhooks?: WebhookCapability;
}) {
  const navigation = useNavigation();
  const [name, setName] = useState(task?.name ?? '');
  const [prompt, setPrompt] = useState(task?.prompt ?? '');
  const [enabled, setEnabled] = useState(task?.enabled ?? true);
  const [visibility, setVisibility] = useState<TaskVisibility>(task?.visibility ?? 'visible');
  const [kind, setKind] = useState(task?.schedule.kind ?? 'weekly');
  const [days, setDays] = useState(task?.schedule.kind === 'weekly' ? task.schedule.weekdays : [1, 2, 3, 4, 5]);
  const [once] = useState(() => taskDateParts(task?.schedule.kind === 'once' ? task.schedule.at : new Date(Date.now() + clockOffset + 3600000).toISOString(), timezone));
  const [date, setDate] = useState(once.date);
  const [time, setTime] = useState(task?.schedule.kind === 'weekly' ? task.schedule.time : once.time);
  const [interval, setInterval] = useState(String(task?.schedule.kind === 'interval' ? task.schedule.minutes : 60));
  const [webhook, setWebhook] = useState<WebhookTrigger>(() => {
    if (task?.schedule.kind !== 'webhook') return ciFailedTrigger();
    const { kind: _, ...trigger } = task.schedule;
    return trigger;
  });
  const [unit, setUnit] = useState<'minutes' | 'hours'>('minutes');
  const [target, setTarget] = useState<TaskTarget>(task?.target ?? { kind: 'new', launch: {}, worktree: false });
  const [launch, setLaunch] = useState<TaskLaunch>(task?.target.kind === 'new' ? task.target.launch : {});
  const [worktree, setWorktree] = useState(task?.target.kind === 'new' && task.target.worktree);
  const [base, setBase] = useState(task?.target.kind === 'new' ? task.target.base ?? '' : '');
  const [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState(false);
  const lock = useRef(false);
  const [error, setError] = useState('');
  const [conflict, setConflict] = useState(false);
  const [folderOpen, setFolderOpen] = useState(false);
  const [catalogLoading, setCatalogLoading] = useState(true);
  const [catalogError, setCatalogError] = useState('');
  const [models, setModels] = useState<ModelOption[]>([]);
  const [accounts, setAccounts] = useState<Accounts>([]);
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  const [probe, setProbe] = useState<Record<string, { disponivel: boolean; motivo: string | null }>>({});
  const [defaultModel, setDefaultModel] = useState('');
  const [retry, setRetry] = useState(0);
  // O `default` da máquina é o último agente usado: numa tarefa ele poderia ser um cobrado por chave que ninguém escolheu.
  const [serverProvider, setServerProvider] = useState<Provider | null | undefined>(undefined);
  const known = launch.provider ?? serverProvider ?? null;
  const provider = known ?? 'claude';
  const change = <T,>(set: (value: T) => void) => (value: T) => { set(value); setDirty(true); setError(''); };
  const patchLaunch = (patch: Partial<TaskLaunch>) => { setLaunch((old) => ({ ...old, ...patch })); setDirty(true); setError(''); };
  const discard = (done: () => void) => Alert.alert(m.scheduled_discard_title(), m.scheduled_discard_body(), [
    { text: m.scheduled_keep_editing(), style: 'cancel' }, { text: m.scheduled_discard(), style: 'destructive', onPress: done },
  ]);
  const close = () => { if (lock.current) return; if (dirty) discard(onClose); else onClose(); };
  usePreventRemove(dirty || busy, ({ data }) => { if (!lock.current) discard(() => navigation.dispatch(data.action)); });

  useEffect(() => {
    let alive = true;
    setCatalogLoading(true); setCatalogError('');
    // Cada lista falha sozinha: o aviso diz qual, e o que veio continua escolhível.
    const failures = new Set<string>();
    const read = <T,>(label: string, request: Promise<T>) => request.catch((e: unknown) => { failures.add(`${label}: ${scheduledError(e)}`); return null; });
    const load = async () => {
      if (target.kind === 'session') {
        const list = await read(m.scheduled_session(), fetchSessionsForServer(server));
        if (alive && list) setSessions(list.filter((s) => s.state !== 'dead' && !isUnlisted(s)));
      } else {
        const providers = await read(m.scheduled_agent(), getProvidersForServer(server));
        if (!alive) return;
        if (providers) setProbe(providers);
        if (!known) {
          // Servidor antigo não manda `task_default`; o novo que não marca nenhum não tem agente de assinatura.
          if (providers) setServerProvider(CREATE_SESSION_PROVIDERS.find((p) => providers[p]?.task_default)
            ?? (Object.values(providers).some((p) => p.task_default !== undefined) || !providers.claude?.disponivel ? null : 'claude'));
          return;
        }
        const [defaults, modelList, accountList] = await Promise.all([
          read(m.scheduled_model(), getSessionDefaultsForServer(server, provider, launch.engine)),
          read(m.scheduled_model(), modelOptionsForServer(server, provider, launch.engine, launch.config_dir, launch.codex_account)),
          read<Array<ConfigDirInfo | CodexAccount>>(m.scheduled_account(),
            provider === 'claude' ? listClaudeConfigsForServer(server) : provider === 'codex' ? getCodexAccountsForServer(server) : Promise.resolve([])),
        ]);
        if (!alive) return;
        setDefaultModel(defaults?.model ?? modelList?.default ?? ''); setModels(modelList?.models ?? []);
        setAccounts(provider === 'claude' ? ((accountList ?? []) as ConfigDirInfo[]).map((a) => ({ id: a.path, label: a.label }))
          : ((accountList ?? []) as CodexAccount[]).map((a) => ({ id: a.id, label: a.name, disabled: a.auth.status !== 'connected' })));
      }
    };
    void load().catch((e) => { failures.add(scheduledError(e)); }).finally(() => { if (alive) { setCatalogError([...failures].join('\n')); setCatalogLoading(false); } });
    return () => { alive = false; };
  }, [server, target.kind, provider, known, launch.engine, launch.config_dir, launch.codex_account, retry]);

  // Lista que falhou não segura a gravação: sem agente no pedido, o servidor decide ao gravar.
  const waitingCatalog = catalogLoading || (target.kind === 'new' && !launch.provider && serverProvider === undefined && !catalogError);
  const save = async () => {
    if (lock.current || waitingCatalog) return;
    const schedule = kind === 'weekly' ? { kind, time, weekdays: days } as const
      : kind === 'interval' ? { kind, minutes: Number(interval) * (unit === 'hours' ? 60 : 1) } as const
      // Numa sessão que já existe todo aviso já cai na mesma conversa, e o servidor recusa o campo.
      : kind === 'webhook' ? { kind, ...webhook, ...(target.kind === 'session' ? { continue_by: undefined } : {}) } as const
      : { kind: 'once' as const, at: task?.schedule.kind === 'once' && date === once.date && time === once.time
        ? task.schedule.at : taskDateToInstant(date, time, timezone) ?? '' };
    const input: ScheduledTaskInput = { name: name.trim(), prompt: prompt.trim(), enabled, schedule,
      ...(visibility !== 'visible' || (task?.visibility && task.visibility !== 'visible') ? { visibility } : {}),
      target: target.kind === 'new' ? { kind: 'new', launch: known ? { ...launch, provider: known } : launch, worktree, ...(base.trim() && worktree ? { base: base.trim() } : {}),
        ...(target.session_name ? { session_name: target.session_name } : {}) } : target };
    const invalid = validateScheduledTask(input, Date.now() + clockOffset, task);
    if (invalid) { setError(validations[invalid]()); return; }
    // O pedido da tarefa vai para o agente quando ela rodar.
    if (!hasAiConsent() && !(await ensureAiConsent())) return;
    lock.current = true; setBusy(true); setError('');
    try { await onSave(input); }
    catch (e) { setError(scheduledError(e)); setConflict((e as { status?: number; code?: string }).status === 409 && !!(e as { code?: string }).code?.includes('revision')); }
    finally { lock.current = false; setBusy(false); }
  };
  const reload = () => discard(() => {
    if (lock.current) return;
    lock.current = true; setBusy(true);
    void onReload().catch((e) => setError(scheduledError(e))).finally(() => { lock.current = false; setBusy(false); });
  });
  // Quem começa pelo GitHub sem ter escrito nada recebe o exemplo do CI, que mostra como o aviso entra no pedido.
  // Em outro serviço o exemplo intocado sai: os campos dele só existem no aviso do GitHub.
  const fillExample = (source: WebhookTrigger['source']) => {
    if (task) return;
    const next = (text: string, example: string) => (source === 'github' ? (text.trim() ? text : example) : (text.trim() === example ? '' : text));
    setName(next(name, m.scheduled_webhook_default_name()));
    setPrompt(next(prompt, defaultPrompt()));
  };
  const pickKind = (next: typeof kind) => {
    change(setKind)(next);
    if (next === 'webhook') fillExample(webhook.source);
  };
  const changeWebhook = (next: WebhookTrigger) => {
    change(setWebhook)(next);
    if (next.source !== webhook.source) fillExample(next.source);
  };
  // Conta e modelo só existem no provedor mostrado: escolher um fixa esse provedor.
  const pinProvider = (value: string): Partial<TaskLaunch> => value && !launch.provider ? { provider } : {};
  // Destino, pasta e catálogo são da máquina: outra máquina começa o destino do zero.
  const pickMachine = (id: string) => {
    if (id === server.id || lock.current) return;
    onMachine?.(id);
    setTarget(target.kind === 'new' ? { kind: 'new', launch: {}, worktree: false } : { kind: 'session', name: '' });
    setLaunch({}); setWorktree(false); setBase(''); setServerProvider(undefined); setFolderOpen(false);
    setSessions([]); setModels([]); setAccounts([]); setProbe({}); setDefaultModel('');
    setDirty(true); setError('');
  };
  const machineLabel = machines.find((x) => x.id === server.id)?.label ?? server.label;
  const accountValue = provider === 'claude' ? launch.config_dir ?? '' : launch.codex_account ?? '';
  const modelValue = (model: ModelOption) => model.provider ? `${model.provider}/${model.id}` : model.id;
  return <KeyboardAvoidingView behavior="padding" automaticOffset style={{ flex: 1 }}><Pagina>
    <Stack.Screen options={{ title: task ? m.scheduled_edit() : m.scheduled_new(), headerLeft: () => <HeaderBack onPress={close} /> }} />
    <MachineGroup>{task || !onMachine
      ? <SettingRow icon="Server" label={m.scheduled_machine()} value={machineLabel} disabled />
      : <SettingRow icon="Server" label={m.scheduled_machine()} value={machineLabel} disabled={busy}
        actions={machines.map((x) => ({ id: x.id, title: x.label, state: x.id === server.id ? 'on' as const : 'off' as const, attributes: { disabled: x.disabled } }))} onAction={pickMachine} />}
    </MachineGroup>
    {task ? <MachineHelp>{m.scheduled_machine_fixed()}</MachineHelp> : null}
    <MachineHelp>{m.scheduled_timezone({ timezone })}</MachineHelp>
    <MachineGroup>
      <MachineField label={m.scheduled_name()} value={name} onChangeText={change(setName)} placeholder={m.scheduled_name_hint()} stacked maxLength={100} editable={!busy} returnKeyType="next" />
      <MachineField label={m.scheduled_prompt()} value={prompt} onChangeText={change(setPrompt)} placeholder={m.scheduled_prompt_hint()} stacked multiline editable={!busy} />
    </MachineGroup>
    <MachineHelp>{m.scheduled_when()}</MachineHelp>
    <Segmented label={m.scheduled_when()} value={kind} disabled={busy} onChange={pickKind} minHeight={44} options={[
      { v: 'once', label: m.scheduled_once() }, { v: 'weekly', label: m.scheduled_weekly() }, { v: 'interval', label: m.scheduled_interval() },
      ...(webhooks || kind === 'webhook' ? [{ v: 'webhook' as const, label: m.scheduled_webhook() }] : []),
    ]} />
    {kind === 'weekly' ? <WeekdayChips value={days} onChange={change(setDays)} disabled={busy} label={m.scheduled_weekdays()} /> : null}
    {kind === 'webhook' ? <WebhookFields value={webhook} onChange={changeWebhook} disabled={busy} capability={webhooks} /> : <MachineGroup>
      {kind === 'once' ? <MachineField label={m.scheduled_date()} value={date} onChangeText={(value) => { const digits = value.replace(/\D/g, '').slice(0, 8); change(setDate)([digits.slice(0, 2), digits.slice(2, 4), digits.slice(4)].filter(Boolean).join('/')); }} placeholder={m.scheduled_date_hint()} keyboardType="number-pad" maxLength={10} editable={!busy} /> : null}
      {kind !== 'interval' ? <MachineField label={m.scheduled_time()} value={time} onChangeText={(value) => { const digits = value.replace(/\D/g, '').slice(0, 4); change(setTime)([digits.slice(0, 2), digits.slice(2)].filter(Boolean).join(':')); }} placeholder={m.scheduled_time_hint()} keyboardType="number-pad" maxLength={5} editable={!busy} /> : <>
        <MachineField label={m.scheduled_every()} value={interval} onChangeText={change(setInterval)} keyboardType="number-pad" editable={!busy} />
        <SettingRow icon="Clock" label={m.scheduled_interval()} value={unit === 'minutes' ? m.scheduled_minutes() : m.scheduled_hours()} disabled={busy}
          actions={[{ id: 'minutes', title: m.scheduled_minutes() }, { id: 'hours', title: m.scheduled_hours() }]} onAction={(v) => change(setUnit)(v as 'minutes' | 'hours')} />
      </>}
    </MachineGroup>}
    <MachineGroup><SettingRow icon="MessageCircle" label={m.scheduled_where()} value={target.kind === 'new' ? m.scheduled_target_new() : m.scheduled_target_session()} disabled={busy}
      actions={[{ id: 'new', title: m.scheduled_target_new() }, { id: 'session', title: m.scheduled_target_session() }]}
      onAction={(v) => change(setTarget)(v !== 'new' ? { kind: 'session', name: '' } : target.kind === 'new' ? target : { kind: 'new', launch, worktree })} /></MachineGroup>
    {target.kind === 'session' ? <>
      <MachineGroup><SettingRow icon="MessageCircle" label={m.scheduled_session()} value={target.name || m.scheduled_select_session()} disabled={busy || catalogLoading || !!catalogError}
        actions={sessions.map((s) => ({ id: s.name, title: s.name }))} onAction={(name) => change(setTarget)({ kind: 'session', name })} /></MachineGroup>
      <MachineHelp>{m.scheduled_session_queue_hint()}</MachineHelp>
      {!catalogLoading && !catalogError && !sessions.length ? <MachineHelp>{m.scheduled_no_sessions()}</MachineHelp> : null}
    </> : <>
      <MachineGroup>
        <SettingRow icon="Folder" label={m.scheduled_folder()} value={launch.cwd || m.scheduled_choose_folder()} disabled={busy} onPress={() => setFolderOpen(!folderOpen)} />
        {folderOpen ? <CwdPicker server={server} selected={launch.cwd} autoSelect={false} compact onPick={(cwd) => patchLaunch({ cwd })} onDone={() => setFolderOpen(false)} /> : null}
        <SettingRow icon="Activity" label={m.scheduled_agent()} value={known ? providerName(provider) : serverProvider === null ? m.scheduled_agent_choose() : catalogError ? m.scheduled_account_default() : m.scheduled_loading()} disabled={busy || catalogLoading}
          actions={CREATE_SESSION_PROVIDERS.map((p) => ({ id: p, title: providerName(p), attributes: { disabled: probe[p]?.disponivel === false } }))}
          onAction={(p) => { setLaunch({ cwd: launch.cwd, provider: p as Provider, ...(launch.read_only ? { read_only: true } : {}) }); setDirty(true); }} />
        {provider === 'claude' || provider === 'codex' ? <SettingRow icon="User" label={m.scheduled_account()} value={accounts.find((a) => a.id === accountValue)?.label ?? (accountValue || m.scheduled_account_default())}
          disabled={busy || catalogLoading || !known} actions={[{ id: '', title: m.scheduled_account_default() }, ...accounts.map((a) => ({ id: a.id, title: a.label, attributes: { disabled: a.disabled } }))]}
          onAction={(value) => patchLaunch({ ...pinProvider(value), ...(provider === 'claude' ? { config_dir: value || null, model: null } : { codex_account: value || null, model: null }) })} /> : null}
        <SettingRow icon="Cpu" label={m.scheduled_model()} value={models.find((model) => modelValue(model) === launch.model)?.name ?? launch.model ?? (defaultModel ? `${m.scheduled_model_default()} · ${defaultModel}` : m.scheduled_model_default())}
          disabled={busy || catalogLoading || !known} actions={[{ id: '', title: m.scheduled_model_default() }, ...models.filter((md) => md.id !== 'default').map((model) => ({ id: modelValue(model), title: model.name ?? model.id }))]}
          onAction={(model) => patchLaunch({ ...pinProvider(model), model: model || null })} />
        <MachineRow title={m.scheduled_worktree()} checked={worktree} disabled={busy} onPress={() => change(setWorktree)(!worktree)} description={m.scheduled_worktree_hint()} />
        {worktree ? <MachineField label={m.scheduled_base()} value={base} onChangeText={change(setBase)} editable={!busy} /> : null}
      </MachineGroup>
    </>}
    {catalogLoading ? <MachineHelp>{target.kind === 'session' ? m.scheduled_loading_sessions() : m.scheduled_loading()}</MachineHelp> : null}
    {catalogError ? <><Notice error text={catalogError} /><MachineGroup><MachineRow title={m.scheduled_retry()} action disabled={busy} onPress={() => setRetry((n) => n + 1)} /></MachineGroup></> : null}
    <MachineHelp>{m.scheduled_visibility()}</MachineHelp>
    <Segmented label={m.scheduled_visibility()} value={visibility} disabled={busy} onChange={change(setVisibility)} minHeight={44} options={[
      { v: 'visible', label: m.scheduled_visibility_visible() },
      { v: 'hidden', label: m.scheduled_visibility_hidden() },
      { v: 'hidden_notify', label: m.scheduled_visibility_hidden_notify() },
    ]} />
    <MachineHelp>{visibility === 'hidden' ? m.scheduled_visibility_hidden_hint() : visibility === 'hidden_notify' ? m.scheduled_visibility_hidden_notify_hint() : m.scheduled_visibility_visible_hint()}</MachineHelp>
    <MachineGroup><MachineRow title={m.scheduled_enabled_on_save()} checked={enabled} disabled={busy} onPress={() => change(setEnabled)(!enabled)} /></MachineGroup>
    {error ? <Notice text={error} error /> : null}
    {conflict ? <MachineGroup><MachineRow title={m.scheduled_reload_draft()} disabled={busy} onPress={reload} /></MachineGroup> : null}
    <MachineGroup>
      <MachineRow title={busy ? m.scheduled_saving() : task ? m.scheduled_save() : m.scheduled_create()} action disabled={busy || waitingCatalog || conflict} onPress={() => void save()} />
      <MachineRow title={m.scheduled_cancel()} disabled={busy} onPress={close} />
    </MachineGroup>
  </Pagina></KeyboardAvoidingView>;
}
