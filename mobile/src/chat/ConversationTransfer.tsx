import { useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, Alert, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  credentialLimitSwitchHarness,
  fetchSessionsForServer,
  getCredentialsForServer,
  getProvidersForServer,
  modelOptionsForServer,
  openCodeModelRow,
  OPENCODE_CREDENTIAL,
  providerName,
  transferConversation,
  type Credencial,
  type LimitSwitchHarness,
  type ModelOption,
  type Server,
  type TransferHarness,
} from '@hangar/core';
import { SettingsList } from '../ui/SettingsList';
import { effortLabel, modelEfforts } from '../features/pills/pills';
import { OpenCodeModelList } from '../features/pills/OpenCodeModelList';
import { recordOpenCodeModel } from '../stores/openCodePicker';
import { toast } from '../ui/Toast';
import { SessionAccountCard } from './SessionAccountCard';
import type { AccountSession } from './sessionAccountOptions';
import * as m from '@hangar/core/src/paraglide/messages';

export function canTransferWithoutJsonl(session: { provider?: string | null; headless?: boolean | null }): boolean {
  return (session.provider === 'antigravity' || session.provider === 'kimi') && !session.headless;
}

export function canTransferSession(
  session: { provider?: string | null; headless?: boolean | null; lifecycle_id?: string | null; jsonl?: string | null; tracked?: boolean | null } | null | undefined,
): boolean {
  if (!session?.lifecycle_id) return false;
  const managedKey = session.lifecycle_id.startsWith('k:') && session.lifecycle_id.length > 2;
  const waitingFirstInput = canTransferWithoutJsonl(session) && !session.jsonl && managedKey;
  if (session.tracked === false && !waitingFirstInput) return false;
  return !!session.jsonl || waitingFirstInput;
}

type DestinationAccount = { credential: Credencial; harness: TransferHarness };
const OPENCODE: DestinationAccount = { harness: 'opencode',
  credential: { id: OPENCODE_CREDENTIAL, tipo: 'chave', nome: 'OpenCode', nome_natural: 'opencode', ativa: true, usos: [] } };
type Catalog = { account: string; models: ModelOption[]; loading: boolean; error: string };

const errorText = (error: unknown) => error instanceof Error ? error.message : m.native_invalid_response();
const normalizePath = (value?: string | null) => value?.replace(/\\/g, '/').replace(/\/$/, '');
const full = (account: Credencial) => account.cota?.estado === 'lida' && account.cota.janelas.some(w => !w.por_modelo && w.pct >= 99);

function isSameAccount(row: Credencial, harness: LimitSwitchHarness, source: AccountSession): boolean {
  if (source.conta && row.id === source.conta) return true;
  if (harness === 'codex' && source.provider === 'codex') {
    if (source.codex_account && row.codex_account === source.codex_account) return true;
    if (source.codex_home && normalizePath(row.path ?? row.id.slice(6)) === normalizePath(source.codex_home)) return true;
  }
  return false;
}

function isEligibleLogin(dest: DestinationAccount): boolean {
  if (dest.harness === 'kimi' || dest.harness === 'opencode') return true;
  if (dest.harness === 'antigravity') return dest.credential.login?.loggedIn !== false;
  return dest.credential.login?.loggedIn === true;
}

function modelKey(harness: TransferHarness, row: ModelOption): string {
  if (harness === 'kimi') {
    return row.alias || (row.provider ? `${row.provider}/${row.id}` : row.id);
  }
  return row.id;
}

function antigravityAccountId(c: Credencial): string | null {
  const raw = c.path ?? c.id.slice('antigravity:'.length);
  const seg = raw.split(/[\\/]/).filter(Boolean).pop();
  if (!seg) return null;
  if (seg === '.gemini') return 'default';
  if (seg.startsWith('.antigravity-') && seg.length > '.antigravity-'.length) return seg.slice('.antigravity-'.length);
  return null;
}

function filterDestinations(
  rows: Credencial[],
  source: AccountSession,
  excludeSameHarness: boolean,
): DestinationAccount[] {
  const out: DestinationAccount[] = [];
  for (const credential of rows) {
    const harness = credentialLimitSwitchHarness(credential);
    if (!harness) continue;
    if (excludeSameHarness && harness === source.provider) continue;
    if (isSameAccount(credential, harness, source)) continue;
    out.push({ credential, harness });
  }
  return out;
}

export function ConversationTransfer({
  server,
  source,
  idle,
  excludeSameHarness = false,
  initialCredentials,
  onDone,
}: {
  server: Server;
  source: AccountSession;
  idle: boolean;
  excludeSameHarness?: boolean;
  initialCredentials?: Credencial[];
  onDone?: () => void;
}) {
  const { theme } = useUnistyles();
  const [accounts, setAccounts] = useState<DestinationAccount[] | null>(() =>
    initialCredentials ? filterDestinations(initialCredentials, source, excludeSameHarness) : null);
  /** O OpenCode não vem nas credenciais; `null` enquanto a máquina não disse se o tem. */
  const [openCode, setOpenCode] = useState<boolean | null>(source.provider === 'opencode' ? false : null);
  const [account, setAccount] = useState('');
  const [model, setModel] = useState('');
  const [effort, setEffort] = useState('');
  const [catalog, setCatalog] = useState<Catalog>({ account: '', models: [], loading: false, error: '' });
  const [error, setError] = useState('');
  const [transferFailure, setTransferFailure] = useState<{ scope: string; message: string } | null>(null);
  const [retry, setRetry] = useState(0);
  const [busy, setBusy] = useState(false);
  const mounted = useRef(false);
  const locked = useRef(false);
  const sourceJsonl = source.jsonl ?? '';
  const identity = JSON.stringify([server.id, server.baseUrl, server.token, source.lifecycle_id, sourceJsonl, excludeSameHarness]);
  const latest = useRef(identity);
  latest.current = identity;
  const threadScope = JSON.stringify([server.id, server.baseUrl, server.token, source.name, source.provider, source.conta, sourceJsonl]);
  const latestThread = useRef(threadScope);
  latestThread.current = threadScope;
  const visibleError = transferFailure?.scope === threadScope ? transferFailure.message : error;

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    if (initialCredentials && retry === 0) {
      setAccounts(filterDestinations(initialCredentials, source, excludeSameHarness));
      setAccount('');
      setError('');
      return;
    }
    let active = true;
    setAccounts(null); setAccount(''); setError('');
    void getCredentialsForServer(server).then(rows => {
      if (active) setAccounts(filterDestinations(rows, source, excludeSameHarness));
    }).catch(e => { if (active) setError(errorText(e)); });
    return () => { active = false; };
  }, [identity, retry, initialCredentials]);

  useEffect(() => {
    if (source.provider === 'opencode') { setOpenCode(false); return; }
    let active = true;
    setOpenCode(null);
    // Sem a resposta ele aparece assim mesmo: a leitura dos modelos é que diz por que não dá.
    void getProvidersForServer(server).then(agents => agents.opencode?.disponivel === true, () => true)
      .then(installed => { if (active) setOpenCode(installed); });
    return () => { active = false; };
  }, [identity, retry]);

  const destinations = accounts && openCode ? [...accounts, OPENCODE] : accounts;
  const chosen = destinations?.find(row => row.credential.id === account);
  useEffect(() => {
    if (!chosen) return;
    let active = true;
    const controller = new AbortController();
    setModel(''); setEffort('');
    setCatalog({ account: chosen.credential.id, models: [], loading: true, error: '' });
    const configDir = chosen.harness === 'claude' ? chosen.credential.path ?? chosen.credential.id.slice(7) : null;
    const accountParam = chosen.harness === 'codex'
      ? chosen.credential.codex_account ?? null
      : chosen.harness === 'antigravity'
        ? antigravityAccountId(chosen.credential)
        : null;
    void modelOptionsForServer(server, chosen.harness, null, configDir, accountParam, controller.signal).then(result => {
      if (!active) return;
      const available = result.models.filter(row => row.id !== 'default');
      setCatalog({ account: chosen.credential.id, models: available, loading: false, error: '' });
      const initial = available.find(row => modelKey(chosen.harness, row) === result.default || row.id === result.default) ?? available[0];
      setModel(initial ? modelKey(chosen.harness, initial) : '');
      setEffort(initial?.default_effort ?? '');
    }).catch(e => {
      if (active) setCatalog({ account: chosen.credential.id, models: [], loading: false, error: errorText(e) });
    });
    return () => { active = false; controller.abort(); };
  }, [identity, account, retry]);

  const models = catalog.account === chosen?.credential.id ? catalog.models : [];
  const openCodeRows = useMemo(() => catalog.models.map(row => openCodeModelRow(row, row.id === model)), [catalog.models, model]);
  const selectedModel = chosen ? models.find(row => modelKey(chosen.harness, row) === model) : undefined;
  const efforts = chosen ? modelEfforts(chosen.harness, models, model) : [];
  const scheduleWhenIdle = !idle;
  const ready = !!chosen
    && isEligibleLogin(chosen)
    && !full(chosen.credential)
    && !!selectedModel
    && source.state !== 'dead'
    && !busy
    && canTransferSession(source);

  const execute = async () => {
    if (!ready || !chosen || locked.current) return;
    locked.current = true; setBusy(true); setError(''); setTransferFailure(null);
    const captured = identity;
    const capturedThread = threadScope;
    try {
      const rows = await fetchSessionsForServer(server);
      const live = rows.find(row => row.name === source.name);
      if (!mounted.current) return;
      if (latest.current !== captured) {
        if (latestThread.current === capturedThread) setTransferFailure({ scope: capturedThread, message: m.native_session_transfer_source_changed() });
        return;
      }
      if (
        !live
        || live.provider !== source.provider
        || live.lifecycle_id !== source.lifecycle_id
        || (live.jsonl ?? '') !== (source.jsonl ?? '')
        || live.state === 'dead'
        || (!scheduleWhenIdle && live.state !== 'idle')
      ) {
        throw new Error(m.native_session_transfer_source_changed());
      }
      const result = await transferConversation(source.name, {
        credential_id: chosen.credential.id,
        source_life: source.lifecycle_id!,
        source_jsonl: source.jsonl ?? '',
        model,
        effort: efforts.length && effort && effort.toLowerCase() !== 'off' ? effort : null,
        ...(scheduleWhenIdle ? { when_idle: true } : {}),
      }, server);
      if ('pending' in result && result.pending) {
        if (!result.handoff) throw new Error(m.native_invalid_response());
        recordOpenCodeModel(chosen.harness, model);
        toast.ok(m.handoff_waiting_agent({ agent: providerName(chosen.harness) }));
        // O servidor já aceitou; fechar é desta instância, e a pessoa pode ter aberto outra no mesmo painel.
        if (mounted.current) onDone?.();
        return;
      }
      if (!result.ok || result.conta !== chosen.credential.id || result.provider !== chosen.harness || !result.transfer_id) {
        throw new Error(m.native_invalid_response());
      }
      recordOpenCodeModel(chosen.harness, model);
      toast.ok(chosen.harness === 'opencode' ? m.mobile_session_switch_agent_success({ agent: providerName(chosen.harness) })
        : m.mobile_session_account_success({ conta: chosen.credential.apelido || chosen.credential.nome }));
      if (mounted.current) onDone?.();
    } catch (e) {
      if (mounted.current && latestThread.current === capturedThread) setTransferFailure({ scope: capturedThread, message: errorText(e) });
    } finally {
      locked.current = false;
      if (mounted.current) setBusy(false);
    }
  };

  const actionLabel = chosen
    ? (scheduleWhenIdle ? m.handoff_schedule_confirm() : m.provider_transfer_confirm({ agent: providerName(chosen.harness) }))
    : '';

  const pickModel = (id: string) => {
    if (id === model) return;
    if (!chosen || busy) return;
    setModel(id);
    setEffort(models.find(row => modelKey(chosen.harness, row) === id)?.default_effort ?? '');
  };

  const confirm = () => {
    if (!ready || !chosen) return;
    const agent = providerName(chosen.harness);
    const pct = chosen.credential.cota?.estado === 'lida'
      ? Math.max(0, ...chosen.credential.cota.janelas.filter(w => !w.por_modelo).map(w => w.pct))
      : 0;
    const warning = pct >= 95 ? `\n\n${m.native_session_transfer_quota_low({ pct })}` : '';
    const bodyText = scheduleWhenIdle
      ? `${m.handoff_schedule_confirm()}\n\n${m.native_session_transfer_help()}`
      : m.native_session_transfer_help();
    Alert.alert(m.provider_transfer_title({ name: source.name, agent }), bodyText + warning, [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: actionLabel, onPress: () => { void execute(); } },
    ]);
  };

  return <View style={styles.body}>
    <Text style={styles.text}>{m.native_session_transfer_help()}</Text>
    {scheduleWhenIdle ? <Text style={styles.text}>{m.handoff_schedule_confirm()}</Text> : null}
    {visibleError ? <Text accessibilityRole="alert" style={styles.error}>{visibleError}</Text> : null}
    {!accounts && !error ? <ActivityIndicator color={theme.tokens.text.muted} /> : null}
    {!accounts && error ? <Pressable accessibilityRole="button" onPress={() => setRetry(n => n + 1)} style={styles.button}><Text style={styles.action}>{m.native_retry()}</Text></Pressable> : null}
    {destinations?.length === 0 && openCode !== null ? <Text style={styles.text}>{m.accounts_none()}</Text> : null}
    {destinations?.map(row => {
      const eligible = isEligibleLogin(row);
      const exhausted = full(row.credential);
      return (
        <SessionAccountCard
          key={row.credential.id}
          current={row.credential.id === account}
          label={row.harness === 'opencode' ? row.credential.nome : `${providerName(row.harness)} · ${row.credential.apelido || row.credential.nome}`}
          noQuota={row.harness === 'opencode'}
          credential={row.harness === 'opencode' ? undefined : row.credential}
          full={exhausted}
          noLogin={!eligible}
          disabled={busy || !eligible || exhausted}
          onPress={() => setAccount(row.credential.id)}
        />
      );
    })}
    {chosen ? <>
      <Text accessibilityRole="header" style={styles.label}>{m.composer_modelo()}</Text>
      {catalog.loading ? <ActivityIndicator color={theme.tokens.text.muted} /> : null}
      {catalog.error ? <><Text accessibilityRole="alert" style={styles.error}>{catalog.error}</Text><Pressable accessibilityRole="button" onPress={() => setRetry(n => n + 1)} style={styles.button}><Text style={styles.action}>{m.native_retry()}</Text></Pressable></> : null}
      {!catalog.loading && !catalog.error && models.length === 0 ? <Text style={styles.text}>{m.native_session_transfer_models_empty()}</Text> : null}
      {chosen.harness === 'opencode' ? models.length ? <OpenCodeModelList style={styles.openCodeModels} items={openCodeRows} onPick={pickModel} /> : null
        : <SettingsList comfortable items={models.map(row => {
          const id = modelKey(chosen.harness, row);
          return { id, label: row.name || id, selected: id === model, disabled: busy };
        })} onPick={pickModel} />}
      {efforts.length ? <><Text accessibilityRole="header" style={styles.label}>{m.composer_esforco()}</Text>
        <SettingsList comfortable searchable={false} items={efforts.map(id => ({ id, label: effortLabel(id), selected: id === effort, disabled: busy }))} onPick={setEffort} /></> : null}
      <Pressable accessibilityRole="button" accessibilityLabel={actionLabel} disabled={!ready} onPress={confirm} style={[styles.button, !ready && styles.disabled]}>
        {busy ? <ActivityIndicator color={theme.tokens.text.muted} /> : <Text style={styles.action}>{actionLabel}</Text>}
      </Pressable>
    </> : null}
  </View>;
}

const styles = StyleSheet.create(theme => ({
  body: { gap: theme.base.space[3] },
  text: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  label: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  error: { fontSize: theme.base.text.sm, color: theme.tokens.status.error },
  action: { fontSize: theme.base.text.base, color: theme.tokens.accent.base },
  button: { minHeight: 44, paddingVertical: theme.base.space[3], justifyContent: 'center' },
  disabled: { opacity: 0.5 },
  openCodeModels: { height: 320 },
}));
