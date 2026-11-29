import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Alert, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { effortLevels, fetchSessionsForServer, getCredentialsForServer, modelOptionsForServer, providerName, transferConversation, type Credencial, type ModelOption, type Server } from '@hangar/core';
import { SettingsList } from '../ui/SettingsList';
import { semEsforco } from '../features/pills/pills';
import { toast } from '../ui/Toast';
import { SessionAccountCard } from './SessionAccountCard';
import { effortLabel } from './effortLabel';
import type { AccountSession } from './sessionAccountOptions';
import * as m from '../paraglide/messages';

type DestinationAccount = Credencial & { tipo: 'claude' | 'codex' };
type Catalog = { account: string; models: ModelOption[]; loading: boolean; error: string };
const errorText = (error: unknown) => error instanceof Error ? error.message : m.native_invalid_response();
const full = (account: Credencial) => account.cota?.estado === 'lida' && account.cota.janelas.some(w => !w.por_modelo && w.pct >= 99);

export function ConversationTransfer({ server, source, idle }: { server: Server; source: AccountSession; idle: boolean }) {
  const { theme } = useUnistyles();
  const [accounts, setAccounts] = useState<DestinationAccount[] | null>(null);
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
  const identity = JSON.stringify([server.id, server.baseUrl, server.token, source.lifecycle_id, source.jsonl]);
  const latest = useRef(identity);
  latest.current = identity;
  const threadScope = JSON.stringify([server.id, server.baseUrl, server.token, source.name, source.provider, source.conta, source.jsonl]);
  const latestThread = useRef(threadScope);
  latestThread.current = threadScope;
  const visibleError = transferFailure?.scope === threadScope ? transferFailure.message : error;
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  useEffect(() => {
    let active = true;
    setAccounts(null); setAccount(''); setError('');
    void getCredentialsForServer(server).then(rows => {
      if (active) setAccounts(rows.filter((row): row is DestinationAccount => (row.tipo === 'claude' || row.tipo === 'codex') && row.id.startsWith(`${row.tipo}:`)));
    }).catch(e => { if (active) setError(errorText(e)); });
    return () => { active = false; };
  }, [identity, retry]);
  const chosen = accounts?.find(row => row.id === account);
  useEffect(() => {
    if (!chosen) return;
    let active = true;
    const controller = new AbortController();
    setModel(''); setEffort('');
    setCatalog({ account: chosen.id, models: [], loading: true, error: '' });
    void modelOptionsForServer(server, chosen.tipo, null, chosen.tipo === 'claude' ? chosen.path ?? chosen.id.slice(7) : null,
      chosen.codex_account, controller.signal).then(result => {
        if (!active) return;
        const available = result.models.filter(row => row.id !== 'default');
        setCatalog({ account: chosen.id, models: available, loading: false, error: '' });
        const initial = available.find(row => row.id === result.default) ?? available[0];
        setModel(initial?.id ?? ''); setEffort(initial?.default_effort ?? '');
      }).catch(e => { if (active) setCatalog({ account: chosen.id, models: [], loading: false, error: errorText(e) }); });
    return () => { active = false; controller.abort(); };
  }, [identity, account, retry]);
  const models = catalog.account === chosen?.id ? catalog.models : [];
  const selectedModel = models.find(row => row.id === model);
  const efforts = chosen?.tipo === 'claude' && semEsforco(model) ? [] : chosen ? effortLevels(chosen.tipo, models, model) : [];
  const ready = !!chosen && chosen.login?.loggedIn === true && !full(chosen) && !!selectedModel && idle && !busy && !!source.lifecycle_id && !!source.jsonl;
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
      if (!live || live.provider !== source.provider || live.lifecycle_id !== source.lifecycle_id || live.jsonl !== source.jsonl || live.state !== 'idle') {
        throw new Error(m.native_session_transfer_source_changed());
      }
      const result = await transferConversation(source.name, { credential_id: chosen.id, source_life: source.lifecycle_id!, source_jsonl: source.jsonl!, model,
        effort: effort || null }, server);
      if (!result.ok || result.conta !== chosen.id || result.provider !== chosen.tipo || !result.transfer_id) throw new Error(m.native_invalid_response());
      toast.ok(m.mobile_session_account_success({ conta: chosen.apelido || chosen.nome }));
    } catch (e) {
      if (mounted.current && latestThread.current === capturedThread) setTransferFailure({ scope: capturedThread, message: errorText(e) });
    } finally {
      locked.current = false;
      if (mounted.current) setBusy(false);
    }
  };
  const confirm = () => {
    if (!ready || !chosen) return;
    const agent = providerName(chosen.tipo);
    const pct = chosen.cota?.estado === 'lida' ? Math.max(0, ...chosen.cota.janelas.filter(w => !w.por_modelo).map(w => w.pct)) : 0;
    const warning = pct >= 95 ? `\n\n${m.native_session_transfer_quota_low({ pct })}` : '';
    Alert.alert(m.provider_transfer_title({ name: source.name, agent }), m.native_session_transfer_help() + warning, [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.provider_transfer_confirm({ agent }), onPress: () => { void execute(); } },
    ]);
  };
  return <View style={styles.body}>
    <Text style={styles.text}>{m.native_session_transfer_help()}</Text>
    {!idle ? <Text style={styles.text}>{m.native_usage_card_move_busy()}</Text> : null}
    {visibleError ? <Text accessibilityRole="alert" style={styles.error}>{visibleError}</Text> : null}
    {!accounts && !error ? <ActivityIndicator color={theme.tokens.text.muted} /> : null}
    {!accounts && error ? <Pressable accessibilityRole="button" onPress={() => setRetry(n => n + 1)} style={styles.button}><Text style={styles.action}>{m.native_retry()}</Text></Pressable> : null}
    {accounts?.length === 0 ? <Text style={styles.text}>{m.accounts_none()}</Text> : null}
    {accounts?.map(row => <SessionAccountCard key={row.id} current={row.id === account} label={`${providerName(row.tipo)} · ${row.apelido || row.nome}`} credential={row}
      full={full(row)} noLogin={row.login?.loggedIn !== true} disabled={busy || row.login?.loggedIn !== true || full(row)} onPress={() => setAccount(row.id)} />)}
    {chosen ? <>
      <Text accessibilityRole="header" style={styles.label}>{m.composer_modelo()}</Text>
      {catalog.loading ? <ActivityIndicator color={theme.tokens.text.muted} /> : null}
      {catalog.error ? <><Text accessibilityRole="alert" style={styles.error}>{catalog.error}</Text><Pressable accessibilityRole="button" onPress={() => setRetry(n => n + 1)} style={styles.button}><Text style={styles.action}>{m.native_retry()}</Text></Pressable></> : null}
      {!catalog.loading && !catalog.error && models.length === 0 ? <Text style={styles.text}>{m.native_session_transfer_models_empty()}</Text> : null}
      <SettingsList comfortable items={models.map(row => ({ id: row.id, label: row.name || row.id, selected: row.id === model, disabled: busy }))}
        onPick={id => { setModel(id); setEffort(models.find(row => row.id === id)?.default_effort ?? ''); }} />
      {efforts.length ? <><Text accessibilityRole="header" style={styles.label}>{m.composer_esforco()}</Text>
        <SettingsList comfortable searchable={false} items={efforts.map(id => ({ id, label: effortLabel(id), selected: id === effort, disabled: busy }))} onPick={setEffort} /></> : null}
      <Pressable accessibilityRole="button" accessibilityLabel={m.provider_transfer_confirm({ agent: providerName(chosen.tipo) })} disabled={!ready} onPress={confirm} style={[styles.button, !ready && styles.disabled]}>
        {busy ? <ActivityIndicator color={theme.tokens.text.muted} /> : <Text style={styles.action}>{m.provider_transfer_confirm({ agent: providerName(chosen.tipo) })}</Text>}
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
}));
