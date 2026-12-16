import { useCallback, useEffect, useRef, useState } from 'react';
import { Alert, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as Linking from 'expo-linking';
import {
  deleteIntegration,
  integrationNeedsAttention,
  isGoogleHangarApp,
  isUnknownIntegration,
  supportsIntegrationOAuth,
  listIntegrationTools,
  openIntegrationOAuthOnDesktop,
  parseLines,
  registrarDiag,
  resolveMobilePublicBaseUrl,
  startIntegrationOAuth,
  testIntegration,
  updateIntegration,
  type IntegrationToolSummary,
  type IntegrationView,
  type OAuthStartResult,
  type PermissionPolicy,
  type Server,
} from '@hangar/core';
import { MachineSheet, Notice } from '../machines/parts';
import { InfoNotice } from '../config/InfoNotice';
import { Segmented } from '../config/Segmented';
import { Disclosure, Tap, Toggle, usePalette } from '../assistant/AssistantPageParts';
import {
  ToolSummaryRow,
  integrationStatusLabel,
  integrationTransportSummary,
} from './IntegrationRows';
import { IntegrationIcon } from './IntegrationIcon';
import { ActionButton, Card, Divider, Dot } from './IntegrationPageParts';
import { integrationErrorText } from './errors';
import { rememberPendingOAuth } from '../../stores/oauthPending';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

const POLICIES: { v: PermissionPolicy; title: () => string; body: () => string }[] = [
  { v: 'read_only', title: m.integrations_policy_read_only, body: m.integrations_policy_read_only_body },
  { v: 'read_free_ask_write', title: m.integrations_policy_ask_write_title, body: m.integrations_policy_ask_write_body },
  { v: 'allow_all', title: m.integrations_policy_allow_all, body: m.integrations_policy_allow_all_body },
];
// Ferramentas à vista antes do "Mostrar as outras".
const TOOLS_SHOWN = 5;

/** Frase amigável do estado que travou; erro sem tradução fica só com o texto cru. */
function friendlyError(view: IntegrationView): string | null {
  if (view.status === 'auth_expired') return m.integrations_err_auth_expired();
  if (view.status === 'auth_required') return m.integrations_err_auth_required();
  return null;
}

/**
 * Aviso do Google à espera de login: no app do Hangar, o do "app não verificado" e a saída pelo projeto próprio; no
 * projeto próprio vencido, o do modo Testing. A mesma regra do desktop (`google_hint_key`).
 */
function googleHint(view: IntegrationView): string | null {
  if (isGoogleHangarApp(view.preset, view.auth.kind)) {
    return view.status === 'auth_required' || view.status === 'auth_expired' ? m.integrations_google_app_warning() : null;
  }
  if (view.preset?.startsWith('google-') && view.status === 'auth_expired') return m.integrations_google_testing_hint();
  return null;
}

/** Folha de detalhes em cartões: estado e login (no aparelho ou repassado ao computador), política, ferramentas, onde vale,
 * fixar, teste, edição e remoção. */
export function IntegrationDetailSheet({
  server,
  integration,
  autoStartOAuth = false,
  onClose,
  onChanged,
  onEdit,
}: {
  server: Server;
  integration: IntegrationView;
  autoStartOAuth?: boolean;
  onClose: () => void;
  onChanged: (updated?: IntegrationView) => void;
  onEdit: (integration: IntegrationView) => void;
}) {
  const [localIntegration, setLocalIntegration] = useState(integration);
  const [tools, setTools] = useState<IntegrationToolSummary[]>([]);
  const [toolsLoading, setToolsLoading] = useState(true);
  const [toolsError, setToolsError] = useState('');
  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);
  const [oauthOpening, setOauthOpening] = useState(false);
  const [oauthStarted, setOauthStarted] = useState(false);
  const [handoff, setHandoff] = useState<OAuthStartResult | null>(null);
  const [desktopOpened, setDesktopOpened] = useState(false);
  const [testSummary, setTestSummary] = useState('');
  const [error, setError] = useState('');
  const [allTools, setAllTools] = useState(false);
  const [someProjects, setSomeProjects] = useState(integration.projects.length > 0);
  const [projectsText, setProjectsText] = useState(integration.projects.join('\n'));
  const alive = useRef(true);
  const autoStartedFor = useRef<string | null>(null);
  const toolsVersionRef = useRef(0);
  const view = localIntegration.id === integration.id ? localIntegration : integration;
  const p = usePalette();
  const { theme } = useUnistyles();
  const currentTargetRef = useRef({ serverId: server.id, baseUrl: server.baseUrl, id: integration.id });
  currentTargetRef.current = { serverId: server.id, baseUrl: server.baseUrl, id: integration.id };

  useEffect(() => {
    setLocalIntegration(integration);
  }, [integration]);

  // Projetos gravados (ou trocados no servidor) voltam a ser o texto do editor.
  const savedProjects = view.projects.join('\n');
  useEffect(() => {
    setProjectsText(savedProjects);
    if (savedProjects) setSomeProjects(true);
  }, [savedProjects]);

  useEffect(() => {
    if (view.status === 'ready') {
      setOauthStarted(false);
      setHandoff(null);
      setDesktopOpened(false);
    }
  }, [view.status]);

  const isSameTarget = (snap: { serverId: string; baseUrl: string; id: string }) => {
    const cur = currentTargetRef.current;
    return alive.current && cur.serverId === snap.serverId && cur.baseUrl === snap.baseUrl && cur.id === snap.id;
  };

  useEffect(() => {
    alive.current = true;
    return () => { alive.current = false; };
  }, []);

  const refreshTools = useCallback(async () => {
    const version = ++toolsVersionRef.current;
    const snap = { serverId: server.id, baseUrl: server.baseUrl, id: integration.id };
    setToolsLoading(true);
    setToolsError('');
    try {
      const list = await listIntegrationTools(server, integration.id);
      if (isSameTarget(snap) && version === toolsVersionRef.current) {
        setTools(list);
        setToolsError('');
      }
    } catch (e) {
      const msg = integrationErrorText(e);
      if (isSameTarget(snap) && version === toolsVersionRef.current) {
        setToolsError(msg || m.integrations_load_error());
      }
      registrarDiag({
        evento: 'integrations.tools_refresh_failed',
        nivel: 'aviso',
        tela: 'integrations',
        codigo: typeof (e as { code?: unknown } | null)?.code === 'string'
          ? (e as { code: string }).code
          : e instanceof Error ? e.name : 'erro',
        detalhe: integration.id,
      }, server.baseUrl);
    } finally {
      if (isSameTarget(snap) && version === toolsVersionRef.current) {
        setToolsLoading(false);
      }
    }
  }, [server, integration.id]);

  useEffect(() => {
    toolsVersionRef.current += 1;
    setTools([]);
    setToolsLoading(true);
    setToolsError('');
    setError('');
    setTestSummary('');
    setOauthStarted(false);
    setHandoff(null);
    setDesktopOpened(false);
    void refreshTools();
    return () => { toolsVersionRef.current += 1; };
  }, [refreshTools]);

  const hangarApp = view.auth.kind === 'oauth_hangar_app';
  const googleNotice = googleHint(view);
  const supportsOAuth = supportsIntegrationOAuth(view);
  const unknownKind = isUnknownIntegration(view);

  const startOAuth = useCallback(async () => {
    if (busy || !supportsOAuth) return;
    const snap = { serverId: server.id, baseUrl: server.baseUrl, id: view.id };
    setBusy(true);
    setOauthOpening(true);
    setOauthStarted(false);
    setHandoff(null);
    setDesktopOpened(false);
    setError('');
    try {
      const result = await startIntegrationOAuth(server, view.id, {
        origin_client: 'mobile',
        public_base_url: resolveMobilePublicBaseUrl(server),
      });
      if (!isSameTarget(snap)) return;
      if (result.mode === 'open_url') {
        const parsed = new URL(result.authorize_url);
        if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
          throw new Error(m.integrations_validation_url());
        }
        // O retorno do app do Hangar (hangar://) chega ao aparelho: ele precisa saber a qual servidor repassar.
        rememberPendingOAuth(result.authorize_url, server);
        await Linking.openURL(parsed.href);
        registrarDiag({
          evento: 'integrations.oauth_browser_opened',
          nivel: 'ok',
          tela: 'integrations',
          detalhe: view.id,
        }, server.baseUrl);
        if (isSameTarget(snap) && view.status !== 'ready') setOauthStarted(true);
      } else {
        setHandoff(result);
      }
    } catch (e) {
      if (isSameTarget(snap)) {
        setError(integrationErrorText(e));
        haptic.error();
      }
    } finally {
      if (isSameTarget(snap)) {
        setOauthOpening(false);
        setBusy(false);
      }
    }
  }, [busy, supportsOAuth, server, view.id, view.status]);

  useEffect(() => {
    if (!autoStartOAuth || !supportsOAuth) return;
    if (autoStartedFor.current === view.id) return;
    autoStartedFor.current = view.id;
    void startOAuth();
  }, [autoStartOAuth, supportsOAuth, view.id, startOAuth]);

  const openOnDesktop = async () => {
    if (busy || !handoff) return;
    const snap = { serverId: server.id, baseUrl: server.baseUrl, id: view.id };
    setBusy(true);
    setError('');
    try {
      await openIntegrationOAuthOnDesktop(server, view.id, handoff.authorize_url);
      if (!isSameTarget(snap)) return;
      setDesktopOpened(true);
      toast.ok(m.integrations_oauth_desktop_opened());
    } catch (e) {
      if (isSameTarget(snap)) {
        setError(integrationErrorText(e));
        haptic.error();
      }
    } finally {
      if (isSameTarget(snap)) setBusy(false);
    }
  };

  const runTest = async () => {
    if (busy) return;
    const snap = { serverId: server.id, baseUrl: server.baseUrl, id: view.id };
    setBusy(true);
    setTesting(true);
    setError('');
    setTestSummary('');
    try {
      const res = await testIntegration(server, view.id);
      if (!isSameTarget(snap)) return;
      if (res.status === 'ready') {
        // Invalida leituras de cache mais antigas para não sobrescrever as ferramentas deste teste.
        toolsVersionRef.current += 1;
        setTools(res.tools);
        setToolsLoading(false);
        setToolsError('');
        setOauthStarted(false);
        setHandoff(null);
        setDesktopOpened(false);
        const ok = m.integrations_test_ok({ n: res.tools.length });
        const msg = res.account_label ? `${ok} · ${res.account_label}` : ok;
        setTestSummary(msg);
        toast.ok(msg);
      } else {
        const translated = res.status === 'auth_required'
          ? m.integrations_err_auth_required()
          : m.integrations_err_auth_expired();
        setError(res.reason ? `${translated} (${res.reason})` : translated);
        haptic.error();
      }
      onChanged();
    } catch (e) {
      if (isSameTarget(snap)) {
        setError(integrationErrorText(e));
        haptic.error();
      }
    } finally {
      if (isSameTarget(snap)) {
        setTesting(false);
        setBusy(false);
      }
    }
  };

  const patch = async (change: Parameters<typeof updateIntegration>[2], reloadTools = false) => {
    if (busy) return;
    const snap = { serverId: server.id, baseUrl: server.baseUrl, id: view.id };
    setBusy(true);
    setError('');
    try {
      const updated = await updateIntegration(server, view.id, change);
      if (!isSameTarget(snap)) return;
      // Aplica o estado retornado antes de reabilitar as chaves para evitar PATCH repetido com valor velho.
      setLocalIntegration(updated);
      if (
        change.policy !== undefined
        || (change.remove_allowed_tools?.length ?? 0) > 0
        || (change.add_allowed_tools?.length ?? 0) > 0
        || change.allowed_tools !== undefined
      ) {
        // Descarta permissões antigas até a leitura pós-PATCH confirmar o novo acesso de cada ferramenta.
        toolsVersionRef.current += 1;
        setTools([]);
      }
      if (reloadTools) await refreshTools();
      toast.ok(m.integrations_saved());
      onChanged(updated);
    } catch (e) {
      if (isSameTarget(snap)) {
        setError(integrationErrorText(e));
        haptic.error();
      }
    } finally {
      if (isSameTarget(snap)) setBusy(false);
    }
  };

  const changePolicy = (policy: PermissionPolicy) => {
    if (policy === view.policy) return;
    void patch({ policy }, true);
  };

  const allowToolAlways = (toolName: string) => {
    void patch({ add_allowed_tools: [toolName] }, true);
  };

  const revokeToolAlways = (toolName: string) => {
    void patch({ remove_allowed_tools: [toolName] }, true);
  };

  const confirmRemove = () => {
    const snap = { serverId: server.id, baseUrl: server.baseUrl, id: view.id };
    Alert.alert(m.integrations_remove_confirm({ name: view.name }), undefined, [
      { text: m.integrations_cancel(), style: 'cancel' },
      {
        text: m.integrations_remove(),
        style: 'destructive',
        onPress: () => {
          setBusy(true);
          setError('');
          void deleteIntegration(server, view.id)
            .then(() => {
              if (!isSameTarget(snap)) return;
              toast.ok(m.integrations_removed());
              onChanged();
              onClose();
            })
            .catch((e: unknown) => {
              if (isSameTarget(snap)) {
                setError(integrationErrorText(e));
                haptic.error();
              }
            })
            .finally(() => {
              if (isSameTarget(snap)) setBusy(false);
            });
        },
      },
    ]);
  };

  const attention = integrationNeedsAttention(view);
  const needsLogin = view.status === 'auth_required' || view.status === 'auth_expired';
  const friendly = friendlyError(view);
  // Endereço e comando só mudam onde a conexão não vem do preset (app do Hangar) nem é de tipo desconhecido.
  const addressEditable = !unknownKind && !hangarApp;
  const bearerMissing = !unknownKind && view.auth.kind === 'bearer' && view.status === 'auth_required';
  const loginAction = () => {
    if (supportsOAuth) void startOAuth();
    else onEdit(view);
  };
  const loginLabel = oauthOpening ? m.integrations_oauth_opening() : m.integrations_login_again();
  const parsedProjects = parseLines(projectsText);
  const projectsChanged = parsedProjects.join('\n') !== view.projects.join('\n');
  const toolsShown = allTools ? tools : tools.slice(0, TOOLS_SHOWN);

  return (
    <MachineSheet title={view.name} onClose={onClose}>
      <Card>
        <View style={styles.top}>
          <IntegrationIcon brand={view.brand} name={view.name} local={view.transport.kind === 'local_stdio'} />
          <View style={styles.topTexts}>
            <View style={styles.statusLine}>
              <Dot color={statusColor(view, theme, p)} />
              <Text style={[styles.status, { color: statusColor(view, theme, p) }]}>
                {needsLogin ? m.integrations_needs_login() : integrationStatusLabel(view.status)}
              </Text>
            </View>
            <Text style={[styles.account, { color: p.sub }]} numberOfLines={2} selectable>{integrationTransportSummary(view)}</Text>
            {view.id !== view.name ? <Text style={[styles.id, { color: p.ter }]} numberOfLines={1} selectable>{view.id}</Text> : null}
          </View>
        </View>
        <Divider />
        <View style={styles.line}>
          <Text style={[styles.lineTitle, { color: p.ink }]}>{view.enabled ? m.integrations_on() : m.integrations_status_disabled()}</Text>
          <Toggle value={view.enabled} label={m.integrations_enabled()} disabled={busy} onChange={(enabled) => void patch({ enabled })} />
        </View>
      </Card>

      {unknownKind ? <InfoNotice text={m.integrations_unknown_kind()} /> : null}

      {attention ? (
        <Card tone={view.status === 'error' ? 'danger' : 'warning'}>
          <Text style={[styles.blockTitle, { color: p.ink }]}>
            {view.status === 'error' ? m.integrations_status_error() : m.integrations_error_title()}
          </Text>
          {friendly ? <Text style={[styles.blockBody, { color: p.sub }]}>{friendly}</Text> : null}
          {view.last_error && friendly ? (
            <Disclosure title={m.integrations_error_tech()}>
              <Text selectable style={[styles.raw, { color: p.sub, backgroundColor: p.canvas }]}>{view.last_error}</Text>
            </Disclosure>
          ) : view.last_error ? (
            <Text selectable style={[styles.raw, { color: p.sub, backgroundColor: p.canvas }]}>{view.last_error}</Text>
          ) : null}
          <View style={styles.buttons}>
            {supportsOAuth || bearerMissing ? (
              <ActionButton kind="primary" label={supportsOAuth ? loginLabel : m.integrations_add_token()}
                disabled={busy || !view.enabled} onPress={loginAction} />
            ) : null}
            {addressEditable ? <ActionButton label={m.integrations_edit_address()} disabled={busy} onPress={() => onEdit(view)} /> : null}
          </View>
        </Card>
      ) : view.last_error ? <Notice text={view.last_error} error /> : null}
      {googleNotice ? <InfoNotice text={googleNotice} /> : null}

      {oauthStarted && view.status !== 'ready' ? <InfoNotice text={m.integrations_oauth_started()} /> : null}
      {handoff ? (
        <Card>
          <Text style={[styles.blockBody, { color: p.ink }]}>
            {handoff.reason ? `${m.integrations_oauth_handoff_title()}: ${handoff.reason}` : m.integrations_oauth_handoff_title()}
          </Text>
          <View style={styles.buttons}>
            <ActionButton kind="primary" label={m.integrations_oauth_open_desktop()} disabled={busy} onPress={() => void openOnDesktop()} />
          </View>
        </Card>
      ) : null}
      {desktopOpened ? <InfoNotice text={m.integrations_oauth_desktop_opened()} /> : null}
      {testSummary ? <InfoNotice text={testSummary} /> : null}
      <Notice text={error} error />

      <Card>
        <Text style={[styles.blockTitle, { color: p.ink }]} accessibilityRole="header">{m.integrations_can_do_heading()}</Text>
        <Text style={[styles.blockBody, { color: p.sub }]}>{m.integrations_can_do_hint()}</Text>
        <View style={styles.options} accessibilityRole="radiogroup" accessibilityLabel={m.integrations_can_do_heading()}>
          {POLICIES.map((opt) => {
            const on = view.policy === opt.v;
            return (
              <Tap key={opt.v} role="radio" checked={on} label={opt.title()} disabled={busy} scale={0.98}
                onPress={() => { if (!on) { haptic.selection(); changePolicy(opt.v); } }}
                style={[styles.option, { borderColor: on ? p.accA(0.55) : p.line2, backgroundColor: on ? p.accA(0.1) : 'transparent' }]}>
                <View style={styles.optionHead}>
                  <Text style={[styles.optionTitle, { color: p.ink }]}>{opt.title()}</Text>
                  <View style={[styles.radio, { borderColor: on ? p.acc : p.line2 }]}>
                    {on ? <View style={[styles.radioDot, { backgroundColor: p.acc }]} /> : null}
                  </View>
                </View>
                <Text style={[styles.optionBody, { color: p.sub }]}>{opt.body()}</Text>
              </Tap>
            );
          })}
        </View>
      </Card>

      <Card>
        <Text style={[styles.blockTitle, { color: p.ink }]} accessibilityRole="header">{m.integrations_tools_heading()}</Text>
        {toolsLoading && tools.length === 0 ? (
          <Text style={[styles.blockBody, { color: p.sub }]}>{m.integrations_loading()}</Text>
        ) : toolsError && tools.length === 0 ? (
          <>
            <Notice text={toolsError} error />
            <View style={styles.buttons}>
              <ActionButton label={m.integrations_retry()} disabled={busy} onPress={() => void refreshTools()} />
            </View>
          </>
        ) : tools.length === 0 ? (
          <Text style={[styles.blockBody, { color: p.sub }]}>{m.integrations_tools_empty()}</Text>
        ) : (
          <>
            <Text style={[styles.blockBody, { color: p.sub }]}>{m.integrations_tools_count_hint({ n: tools.length })}</Text>
            <View style={[styles.table, { borderColor: p.line }]}>
              <View style={styles.tableInner}>
              {toolsShown.map((tool) => (
                <ToolSummaryRow
                  key={tool.name}
                  tool={tool}
                  policy={view.policy}
                  busy={busy}
                  onAllowAlways={allowToolAlways}
                  onRevokeAlways={revokeToolAlways}
                />
              ))}
              </View>
            </View>
            {!allTools && tools.length > TOOLS_SHOWN ? (
              <ActionButton kind="ghost" label={m.integrations_tools_show_more({ n: tools.length - TOOLS_SHOWN })} onPress={() => setAllTools(true)} />
            ) : null}
          </>
        )}
      </Card>

      <Card>
        <Text style={[styles.blockTitle, { color: p.ink }]} accessibilityRole="header">{m.integrations_where_title()}</Text>
        <Text style={[styles.blockBody, { color: p.sub }]}>{m.integrations_where_hint()}</Text>
        <Segmented<'all' | 'some'>
          label={m.integrations_where_title()}
          value={someProjects ? 'some' : 'all'}
          disabled={busy}
          minHeight={44}
          options={[
            { v: 'all', label: m.integrations_projects_all() },
            { v: 'some', label: m.integrations_where_some() },
          ]}
          onChange={(next) => {
            haptic.selection();
            setSomeProjects(next === 'some');
            if (next === 'all' && view.projects.length > 0) void patch({ projects: [] });
          }}
        />
        {someProjects ? (
          <>
            <TextInput
              value={projectsText}
              onChangeText={setProjectsText}
              editable={!busy}
              multiline
              autoCapitalize="none"
              autoCorrect={false}
              accessibilityLabel={m.integrations_field_projects()}
              placeholder={m.integrations_field_projects_hint()}
              placeholderTextColor={p.ter}
              style={[styles.input, { color: p.ink, borderColor: p.line2, backgroundColor: p.canvas }]}
            />
            <Text style={[styles.hint, { color: p.ter }]}>{m.integrations_field_projects_hint()}</Text>
            <View style={styles.buttons}>
              <ActionButton kind="primary" label={m.integrations_save()} a11yLabel={`${m.integrations_save()} ${m.integrations_field_projects()}`}
                disabled={busy || !projectsChanged} onPress={() => void patch({ projects: parsedProjects })} />
            </View>
          </>
        ) : null}
        <Divider />
        <View style={styles.line}>
          <View style={styles.lineTexts}>
            <Text style={[styles.lineTitle, { color: p.ink }]}>{m.integrations_pinned_title()}</Text>
            <Text style={[styles.blockBody, { color: p.sub }]}>{m.integrations_pinned_body()}</Text>
          </View>
          <Toggle value={view.pinned} label={m.integrations_pinned_title()} disabled={busy} onChange={(pinned) => void patch({ pinned })} />
        </View>
      </Card>

      <View style={styles.footer}>
        <View style={styles.buttons}>
          <ActionButton label={testing ? m.integrations_testing() : m.integrations_test_connection()} disabled={busy || !view.enabled}
            onPress={() => void runTest()} />
          {supportsOAuth && !attention ? (
            <ActionButton label={oauthOpening ? m.integrations_oauth_opening() : needsLogin ? m.integrations_login_again() : m.integrations_reconnect()}
              kind={needsLogin ? 'primary' : 'plain'} disabled={busy || !view.enabled} onPress={() => void startOAuth()} />
          ) : null}
          {bearerMissing && !attention ? <ActionButton label={m.integrations_add_token()} disabled={busy} onPress={() => onEdit(view)} /> : null}
          {unknownKind ? null : <ActionButton kind="ghost" label={m.integrations_edit()} disabled={busy} onPress={() => onEdit(view)} />}
        </View>
        <Divider />
        <View style={styles.buttons}>
          <ActionButton kind="ghost" danger label={m.integrations_remove()} disabled={busy} onPress={confirmRemove} />
        </View>
      </View>
    </MachineSheet>
  );
}

/** Cor do estado: verde conectada, aviso no login, erro no erro e apagada desligada. */
function statusColor(view: IntegrationView, theme: ReturnType<typeof useUnistyles>['theme'], p: ReturnType<typeof usePalette>): string {
  if (view.status === 'ready') return theme.tokens.status.success;
  if (view.status === 'error') return theme.tokens.status.error;
  if (view.status === 'disabled') return p.ter;
  return theme.tokens.status.warning;
}

const styles = StyleSheet.create((theme) => ({
  top: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  topTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  statusLine: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  status: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  account: { ...theme.type.meta },
  id: { ...theme.type.mono },
  line: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[3] },
  lineTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  lineTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  blockTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  blockBody: { ...theme.type.meta },
  hint: { ...theme.type.caption },
  raw: { ...theme.type.mono, padding: theme.base.space[2], borderRadius: theme.base.radius.sm, overflow: 'hidden' },
  buttons: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[2] },
  options: { gap: theme.base.space[2] },
  option: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[1] },
  optionHead: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  optionTitle: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  optionBody: { ...theme.type.meta },
  radio: { width: 18, height: 18, borderRadius: theme.base.radius.full, borderWidth: 1.5, alignItems: 'center', justifyContent: 'center' },
  radioDot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  table: { borderWidth: 1, borderRadius: theme.base.radius.md, overflow: 'hidden' },
  // A primeira linha traz o fio de cima: sobe 1 para não dobrar com a borda da tabela.
  tableInner: { marginTop: -1 },
  input: { minHeight: 88, borderWidth: 1, borderRadius: theme.base.radius.sm, padding: theme.base.space[3], fontSize: theme.base.text.sm,
    textAlignVertical: 'top' },
  footer: { gap: theme.base.space[3], paddingHorizontal: theme.base.space[1] },
}));
