import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, Switch, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Stack } from 'expo-router';
import {
  credentialLimitSwitchHarness,
  getCredentialsForServer,
  getLimitSwitchConfigForServer,
  providerName,
  saveLimitSwitchConfigForServer,
  type Credencial,
  type LimitSwitchConfig,
  type LimitSwitchHarness,
  type Server,
} from '@hangar/core';
import { Pagina } from '../config/Pagina';
import { InfoNotice } from '../config/InfoNotice';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors } from '../config/colors';
import { useServers } from '../../stores/servers';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';

const errorText = (cause: unknown) =>
  cause instanceof Error && cause.message ? cause.message : m.native_invalid_response();

const readCredentials = (server: Server) => getCredentialsForServer(server).then(
  (credentials) => ({ credentials, error: null as string | null }),
  (err: unknown) => ({ credentials: [] as Credencial[], error: errorText(err) }),
);

function accountStatusText(c: Credencial, harness: LimitSwitchHarness): string {
  if (harness !== 'kimi' && c.login?.loggedIn === false) return m.limit_switch_account_logged_out();
  if (c.cota?.estado === 'lida') {
    const windows = c.cota.janelas.filter((w) => !w.por_modelo && Number.isFinite(w.pct));
    const fallback = windows.length ? windows : c.cota.janelas.filter((w) => Number.isFinite(w.pct));
    if (fallback.length) {
      const pct = Math.round(Math.max(...fallback.map((w) => w.pct)));
      return m.limit_switch_account_quota_pct({ pct });
    }
  }
  return m.limit_switch_account_no_quota();
}

function sameConfig(a: LimitSwitchConfig, b: LimitSwitchConfig): boolean {
  return a.enabled === b.enabled
    && a.allow_cross_harness === b.allow_cross_harness
    && a.harness_order.join(',') === b.harness_order.join(',')
    && [...a.disabled_accounts].sort().join('\n') === [...b.disabled_accounts].sort().join('\n');
}

type LoadState =
  | { kind: 'loading' }
  | { kind: 'old' }
  | { kind: 'error'; error: string }
  | { kind: 'ready'; config: LimitSwitchConfig; credentials: Credencial[]; accountsError: string | null };

export default function LimitSwitchScreen() {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const ready = useServers((s) => s.ready);
  const server = useServers((s) => s.active());
  const serverKey = server ? `${server.id}@${server.baseUrl}:${server.token}` : '';

  const [state, setState] = useState<LoadState>({ kind: 'loading' });
  const [draft, setDraft] = useState<LimitSwitchConfig | null>(null);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState('');
  const seq = useRef(0);
  // Separada de `seq`: o salvar não descarta a releitura das contas, e a leitura inteira descarta.
  const accountsSeq = useRef(0);
  const [accountsLoading, setAccountsLoading] = useState(false);

  const load = useCallback(() => {
    if (!server) return;
    const n = ++seq.current;
    ++accountsSeq.current;
    setAccountsLoading(false);
    setState({ kind: 'loading' });
    setDraft(null);
    setSaveError('');
    setSaving(false);
    void Promise.all([
      getLimitSwitchConfigForServer(server),
      readCredentials(server),
    ]).then(([config, creds]) => {
      if (n !== seq.current) return;
      if (config === null) {
        setState({ kind: 'old' });
        return;
      }
      setState({ kind: 'ready', config, credentials: creds.credentials, accountsError: creds.error });
      setDraft(config);
    }).catch((err) => {
      if (n !== seq.current) return;
      setState({ kind: 'error', error: errorText(err) });
    });
  }, [server]);

  useEffect(() => {
    if (ready && server) load();
  }, [ready, serverKey, load]);

  // Só a lista de contas: o rascunho ainda não salvo continua.
  const reloadAccounts = useCallback(() => {
    if (!server) return;
    const n = ++accountsSeq.current;
    setAccountsLoading(true);
    void readCredentials(server).then((creds) => {
      if (n !== accountsSeq.current) return;
      setAccountsLoading(false);
      setState((prev) => (prev.kind === 'ready' ? { ...prev, credentials: creds.credentials, accountsError: creds.error } : prev));
    });
  }, [server]);

  const accounts = useMemo(() => {
    if (state.kind !== 'ready' || !draft) return [];
    const order = new Map(draft.harness_order.map((h, i) => [h, i]));
    return state.credentials
      .map((credential) => ({ credential, harness: credentialLimitSwitchHarness(credential) }))
      .filter((row): row is { credential: Credencial; harness: LimitSwitchHarness } => row.harness !== null)
      .sort((a, b) => (order.get(a.harness) ?? 99) - (order.get(b.harness) ?? 99)
        || (a.credential.apelido || a.credential.nome).localeCompare(b.credential.apelido || b.credential.nome));
  }, [state, draft]);

  const dirty = state.kind === 'ready' && draft !== null && !sameConfig(state.config, draft);

  const updateDraft = (fn: (cur: LimitSwitchConfig) => LimitSwitchConfig) => {
    if (saving || !draft) return;
    setSaveError('');
    setDraft(fn(draft));
  };

  const moveHarness = (index: number, delta: -1 | 1) => {
    if (!draft || saving) return;
    const target = index + delta;
    if (target < 0 || target >= draft.harness_order.length) return;
    haptic.selection();
    updateDraft((cur) => {
      const next = [...cur.harness_order];
      [next[index], next[target]] = [next[target], next[index]];
      return { ...cur, harness_order: next };
    });
  };

  const toggleAccount = (id: string) => {
    if (!draft || saving) return;
    haptic.selection();
    updateDraft((cur) => {
      const disabled = cur.disabled_accounts.includes(id)
        ? cur.disabled_accounts.filter((x) => x !== id)
        : [...cur.disabled_accounts, id];
      return { ...cur, disabled_accounts: disabled };
    });
  };

  const save = () => {
    if (!server || !draft || saving || !dirty) return;
    const n = ++seq.current;
    setSaving(true);
    setSaveError('');
    void saveLimitSwitchConfigForServer(server, draft).then((saved) => {
      if (n !== seq.current) return;
      setSaving(false);
      setDraft(saved);
      setState((prev) => (prev.kind === 'ready' ? { ...prev, config: saved } : prev));
      toast.ok(m.limit_switch_saved());
    }).catch((err) => {
      if (n !== seq.current) return;
      setSaving(false);
      const msg = m.limit_switch_save_failed({ error: errorText(err) });
      setSaveError(msg);
      toast.erro(msg);
    });
  };

  let body: ReactNode;
  if (!ready || (server && state.kind === 'loading')) {
    body = (
      <View style={styles.center}>
        <ActivityIndicator color={c.muted} />
        <Text style={[styles.hint, { color: c.muted }]}>{m.native_server_loading()}</Text>
      </View>
    );
  } else if (!server) {
    body = <InfoNotice text={m.maquinas_vazio()} />;
  } else if (state.kind === 'old') {
    body = <InfoNotice text={m.limit_switch_server_old()} />;
  } else if (state.kind === 'error') {
    body = (
      <SectionCard>
        <View style={[styles.row, { borderTopColor: c.border }]}>
          <Text accessibilityRole="alert" style={[styles.error, { color: theme.tokens.status.error }]}>
            {m.limit_switch_load_failed({ error: state.error })}
          </Text>
        </View>
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={m.native_retry()}
          onPress={load}
          style={({ pressed }) => [styles.actionRow, { borderTopColor: c.border }, pressed && { backgroundColor: c.hover }]}
        >
          <Text style={[styles.actionText, { color: c.accent }]}>{m.native_retry()}</Text>
        </Pressable>
      </SectionCard>
    );
  } else if (state.kind === 'ready' && draft) {
    body = <>
      <SectionCard>
        <View style={[styles.row, { borderTopColor: c.border }]}>
          <View style={styles.texts}>
            <Text style={[styles.title, { color: c.text }]}>{m.limit_switch_enabled()}</Text>
            <Text style={[styles.desc, { color: c.muted }]}>{m.limit_switch_enabled_desc()}</Text>
          </View>
          <Switch
            accessibilityLabel={m.limit_switch_enabled()}
            value={draft.enabled}
            disabled={saving}
            onValueChange={(enabled) => {
              haptic.selection();
              updateDraft((cur) => ({ ...cur, enabled }));
            }}
          />
        </View>
        <View style={[styles.row, { borderTopColor: c.border }]}>
          <View style={styles.texts}>
            <Text style={[styles.title, { color: c.text }]}>{m.limit_switch_cross_harness()}</Text>
            <Text style={[styles.desc, { color: c.muted }]}>{m.limit_switch_cross_harness_desc()}</Text>
          </View>
          <Switch
            accessibilityLabel={m.limit_switch_cross_harness()}
            value={draft.allow_cross_harness}
            disabled={saving || !draft.enabled}
            onValueChange={(allow_cross_harness) => {
              haptic.selection();
              updateDraft((cur) => ({ ...cur, allow_cross_harness }));
            }}
          />
        </View>
      </SectionCard>

      <SectionCard icon="ListOrdered" title={m.limit_switch_order_title()} subtitle={m.limit_switch_order_desc()}>
        {draft.harness_order.map((harness, i) => {
          const name = providerName(harness);
          const first = i === 0;
          const last = i === draft.harness_order.length - 1;
          return (
            <View key={harness} style={[styles.row, { borderTopColor: c.border }]}>
              <Text style={[styles.rank, { color: c.muted }]}>{i + 1}.</Text>
              <ProviderGlyph provider={harness} size={22} />
              <Text style={[styles.title, styles.grow, { color: c.text }]}>{name}</Text>
              <View style={styles.moveGroup}>
                <Pressable
                  accessibilityRole="button"
                  accessibilityLabel={`${m.limit_switch_move_up()} ${name}`}
                  accessibilityState={{ disabled: first || saving }}
                  disabled={first || saving}
                  onPress={() => moveHarness(i, -1)}
                  style={({ pressed }) => [styles.moveBtn, (first || saving) && styles.disabled, pressed && { backgroundColor: c.hover }]}
                >
                  <Icon name="ChevronUp" size={18} color={c.muted} />
                </Pressable>
                <Pressable
                  accessibilityRole="button"
                  accessibilityLabel={`${m.limit_switch_move_down()} ${name}`}
                  accessibilityState={{ disabled: last || saving }}
                  disabled={last || saving}
                  onPress={() => moveHarness(i, 1)}
                  style={({ pressed }) => [styles.moveBtn, (last || saving) && styles.disabled, pressed && { backgroundColor: c.hover }]}
                >
                  <Icon name="ChevronDown" size={18} color={c.muted} />
                </Pressable>
              </View>
            </View>
          );
        })}
      </SectionCard>

      <SectionCard icon="User" title={m.limit_switch_accounts_title()} subtitle={m.limit_switch_accounts_desc()}>
        {state.accountsError ? <>
          <View style={[styles.row, { borderTopColor: c.border }]}>
            <Text accessibilityRole="alert" style={[styles.error, { color: theme.tokens.status.error }]}>
              {m.limit_switch_load_failed({ error: state.accountsError })}
            </Text>
          </View>
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={m.native_retry()}
            accessibilityState={{ disabled: accountsLoading, busy: accountsLoading }}
            disabled={accountsLoading}
            onPress={reloadAccounts}
            style={({ pressed }) => [styles.actionRow, { borderTopColor: c.border }, accountsLoading && styles.disabled, pressed && { backgroundColor: c.hover }]}
          >
            {accountsLoading ? <ActivityIndicator color={c.muted} /> : <Text style={[styles.actionText, { color: c.accent }]}>{m.native_retry()}</Text>}
          </Pressable>
        </> : accounts.length === 0 ? (
          <View style={[styles.row, { borderTopColor: c.border }]}>
            <Text style={[styles.desc, { color: c.muted }]}>{m.limit_switch_accounts_empty()}</Text>
          </View>
        ) : accounts.map(({ credential, harness }) => {
          const label = credential.apelido || credential.nome;
          const fullLabel = `${providerName(harness)} · ${label}`;
          const enabled = !draft.disabled_accounts.includes(credential.id);
          return (
            <View key={credential.id} style={[styles.row, { borderTopColor: c.border }]}>
              <ProviderGlyph provider={harness} size={22} />
              <View style={styles.texts}>
                <Text style={[styles.title, { color: c.text }]}>{fullLabel}</Text>
                <Text style={[styles.desc, { color: c.muted }]}>{accountStatusText(credential, harness)}</Text>
              </View>
              <Switch
                accessibilityLabel={fullLabel}
                value={enabled}
                disabled={saving}
                onValueChange={() => toggleAccount(credential.id)}
              />
            </View>
          );
        })}
      </SectionCard>

      {saveError ? (
        <Text accessibilityRole="alert" style={[styles.error, { color: theme.tokens.status.error }]}>{saveError}</Text>
      ) : null}

      <SectionCard>
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={saving ? m.native_server_saving() : m.native_save()}
          accessibilityState={{ disabled: !dirty || saving, busy: saving }}
          disabled={!dirty || saving}
          onPress={save}
          style={({ pressed }) => [
            styles.actionRow,
            { borderTopColor: c.border },
            (!dirty || saving) && styles.disabled,
            pressed && { backgroundColor: c.hover },
          ]}
        >
          <Text style={[styles.actionText, { color: c.accent }]}>
            {saving ? m.native_server_saving() : m.native_save()}
          </Text>
        </Pressable>
      </SectionCard>
    </>;
  }

  return (
    <Pagina>
      <Stack.Screen options={{ title: m.settings_limit_switch() }} />
      <InfoNotice text={m.limit_switch_intro()} />
      {body}
    </Pagina>
  );
}

const styles = StyleSheet.create((theme) => ({
  center: { alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[6] },
  hint: { fontSize: theme.base.text.sm },
  row: {
    minHeight: 56,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[3],
    borderTopWidth: 1,
  },
  texts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  grow: { flex: 1, minWidth: 0 },
  rank: { fontSize: theme.base.text.sm, fontFamily: theme.base.fontMono, minWidth: 20 },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.medium },
  desc: { fontSize: theme.base.text.xs, lineHeight: 18 },
  error: { fontSize: theme.base.text.sm },
  moveGroup: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  moveBtn: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.sm },
  actionRow: {
    minHeight: 52,
    alignItems: 'center',
    justifyContent: 'center',
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[3],
    borderTopWidth: 1,
  },
  actionText: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  disabled: { opacity: 0.45 },
}));
