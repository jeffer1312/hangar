import { useCallback, useEffect, useRef, useState } from 'react';
import { Alert, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as Linking from 'expo-linking';
import {
  deleteIntegration,
  integrationNeedsAttention,
  isGoogleHangarApp,
  isUnknownIntegration,
  isUnreadableIntegration,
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
  type RemoteMachine,
  type Server,
} from '@hangar/core';
import { MachineSheet, Notice } from '../machines/parts';
import { keptGet, keptSet, keptSince, useKept } from '../config/keptState';
import { InfoNotice } from '../config/InfoNotice';
import { Segmented } from '../config/Segmented';
import { Disclosure, Toggle, usePalette } from '../assistant/AssistantPageParts';
import {
  ToolSummaryRow,
  integrationStatusLabel,
  integrationTransportSummary,
} from './IntegrationRows';
import { IntegrationIcon, integrationStatusColor } from './IntegrationIcon';
import { ActionButton, Card, Divider, Dot, PolicyOptions } from './IntegrationPageParts';
import { integrationErrorText } from './errors';
import { OtherMachinesCard } from './RemoteMachines';
import { rememberPendingOAuth } from '../../stores/oauthPending';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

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
function googleHint(view: IntegrationView, presetGroup: string | null | undefined): string | null {
  if (isGoogleHangarApp(view.preset, view.auth.kind)) {
    return view.status === 'auth_required' || view.status === 'auth_expired' ? m.integrations_google_app_warning() : null;
  }
  if (presetGroup === 'google' && view.status === 'auth_expired') return m.integrations_google_testing_hint();
  return null;
}

/** Folha de detalhes em cartões: estado e login (no aparelho ou repassado ao computador), política, ferramentas, onde vale,
 * fixar, outras máquinas, teste, edição e remoção. */
export function IntegrationDetailSheet({
  keep,
  server,
  integration,
  presetGroup,
  autoStartOAuth = false,
  onClose,
  onChanged,
  onEdit,
  machines = null,
  machinesError = '',
  onRetryMachines,
  onCopyTo,
}: {
  /** Prefixo do keptState desta abertura: teste, login e erro continuam com a tela fechada e aparecem ao voltar. */
  keep: string;
  server: Server;
  integration: IntegrationView;
  /** Família do preset no catálogo (`google`): escolhe o aviso do login. */
  presetGroup?: string | null;
  autoStartOAuth?: boolean;
  onClose: () => void;
  onChanged: (updated?: IntegrationView) => void;
  onEdit: (integration: IntegrationView) => void;
  /** Outras máquinas do dono (C7); `null` enquanto lê. */
  machines?: RemoteMachine[] | null;
  machinesError?: string;
  onRetryMachines?: () => void;
  onCopyTo?: (integration: IntegrationView) => void;
}) {
  const [localIntegration, setLocalIntegration] = useState(integration);
  const [tools, setTools] = useState<IntegrationToolSummary[]>([]);
  const [toolsLoading, setToolsLoading] = useState(true);
  const [toolsError, setToolsError] = useState('');
  const [busy, setBusy] = useKept(`${keep}:busy`, false);
  const [testing, setTesting] = useKept(`${keep}:testing`, false);
  const [oauthOpening, setOauthOpening] = useKept(`${keep}:oauthOpening`, false);
  const [oauthStarted, setOauthStarted] = useKept(`${keep}:oauthStarted`, false);
  const [handoff, setHandoff] = useKept<OAuthStartResult | null>(`${keep}:handoff`, null);
  const [desktopOpened, setDesktopOpened] = useKept(`${keep}:desktopOpened`, false);
  const [testSummary, setTestSummary] = useKept(`${keep}:testSummary`, '');
  const [error, setError] = useKept(`${keep}:error`, '');
  // Ferramentas do último teste: a abertura que estiver na tela quando ele terminar é que as mostra.
  const [tested, setTested] = useKept<{ n: number; tools: IntegrationToolSummary[] } | null>(`${keep}:tested`, null);
  const [allTools, setAllTools] = useState(false);
  const toolsVersionRef = useRef(0);
  const view = localIntegration.id === integration.id ? localIntegration : integration;
  const unreadable = isUnreadableIntegration(view);
  const p = usePalette();
  const { theme } = useUnistyles();
  const currentTargetRef = useRef({ serverId: server.id, baseUrl: server.baseUrl, id: integration.id });
  currentTargetRef.current = { serverId: server.id, baseUrl: server.baseUrl, id: integration.id };

  useEffect(() => {
    setLocalIntegration(integration);
  }, [integration]);

  // Rascunho dos projetos, guardado com a folha; `null` segue o que está gravado.
  const savedProjects = view.projects.join('\n');
  const [projectsDraft, setProjectsDraft] = useKept<{ some: boolean; text: string } | null>(`${keep}:projects`, null);
  const someProjects = projectsDraft?.some ?? savedProjects !== '';
  const projectsText = projectsDraft?.text ?? savedProjects;
  const setSomeProjects = (some: boolean) => setProjectsDraft({ some, text: projectsText });
  const setProjectsText = (text: string) => setProjectsDraft({ some: someProjects, text });
  // Projetos gravados (ou trocados no servidor) voltam a ser o texto do editor; reabrir a folha não apaga o rascunho.
  const shownProjects = useRef(savedProjects);
  useEffect(() => {
    if (shownProjects.current === savedProjects) return;
    shownProjects.current = savedProjects;
    setProjectsDraft(null);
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
    return cur.serverId === snap.serverId && cur.baseUrl === snap.baseUrl && cur.id === snap.id;
  };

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

  // Teste, login e erro desta abertura ficam: voltar à tela não os apaga.
  // As ferramentas do teste que terminou com a folha fechada ficam à vista até a releitura (e se ela falhar).
  const testedRef = useRef(tested);
  testedRef.current = tested;
  useEffect(() => {
    toolsVersionRef.current += 1;
    setTools(testedRef.current?.tools ?? []);
    setToolsLoading(true);
    setToolsError('');
    if (!unreadable) void refreshTools();
    return () => { toolsVersionRef.current += 1; };
  }, [refreshTools, unreadable]);

  // Teste que terminou com esta abertura na tela, mesmo começado em outra: as ferramentas dele valem sobre leituras antigas.
  const shownTest = useRef(tested?.n);
  useEffect(() => {
    if (!tested || tested.n === shownTest.current) return;
    shownTest.current = tested.n;
    toolsVersionRef.current += 1;
    setTools(tested.tools);
    setToolsLoading(false);
    setToolsError('');
  }, [tested]);

  const hangarApp = view.auth.kind === 'oauth_hangar_app';
  const googleNotice = googleHint(view, presetGroup);
  const supportsOAuth = supportsIntegrationOAuth(view);
  const unknownKind = isUnknownIntegration(view);

  const startOAuth = useCallback(async () => {
    if (busy || !supportsOAuth) return;
    const snap = { serverId: server.id, baseUrl: server.baseUrl, id: view.id };
    // A folha antiga guarda o servidor dela: só a troca de servidor de verdade barra o navegador; sair da tela, não.
    const sameScope = keptSince(`${keep}:oauth`);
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
      if (!isSameTarget(snap) || !sameScope()) return;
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
  }, [busy, supportsOAuth, server, view.id, view.status, keep]);

  useEffect(() => {
    if (!autoStartOAuth || !supportsOAuth) return;
    // Guardado: voltar à tela não abre o navegador de novo.
    if (keptGet(`${keep}:autoStarted`, null) === view.id) return;
    keptSet(`${keep}:autoStarted`, view.id);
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
        setTested((prev) => ({ n: (prev?.n ?? 0) + 1, tools: res.tools }));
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

  /** `true` quando o servidor gravou a mudança desta integração. */
  const patch = async (change: Parameters<typeof updateIntegration>[2], reloadTools = false): Promise<boolean> => {
    if (busy) return false;
    const snap = { serverId: server.id, baseUrl: server.baseUrl, id: view.id };
    setBusy(true);
    setError('');
    try {
      const updated = await updateIntegration(server, view.id, change);
      if (!isSameTarget(snap)) return false;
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
      return true;
    } catch (e) {
      if (isSameTarget(snap)) {
        setError(integrationErrorText(e));
        haptic.error();
      }
      return false;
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

  // O erro de conexão fica fora da faixa da lista, mas o detalhe mostra a caixa com o motivo.
  const attention = integrationNeedsAttention(view) || view.status === 'error';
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
  const statusTone = integrationStatusColor(view.status, theme, p.ter);

  // Sem configuração legível não há o que ligar, testar, editar nem autenticar: só o motivo e o Remover.
  if (unreadable) return (
    <MachineSheet title={view.name} onClose={onClose}>
      <Card tone="danger">
        <Text style={[styles.blockTitle, { color: p.ink }]}>{integrationTransportSummary(view)}</Text>
        {view.last_error ? <Text selectable style={[styles.raw, { color: p.sub, backgroundColor: p.canvas }]}>{view.last_error}</Text> : null}
      </Card>
      <Notice text={error} error />
      <View style={styles.footer}>
        <View style={styles.buttons}>
          <ActionButton kind="ghost" danger label={m.integrations_remove()} disabled={busy} onPress={confirmRemove} />
        </View>
      </View>
    </MachineSheet>
  );

  return (
    <MachineSheet title={view.name} onClose={onClose}>
      <Card>
        <View style={styles.top}>
          <IntegrationIcon brand={view.brand} name={view.name} local={view.transport.kind === 'local_stdio'} />
          <View style={styles.topTexts}>
            <View style={styles.statusLine}>
              <Dot color={statusTone} />
              <Text style={[styles.status, { color: statusTone }]}>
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
            {(supportsOAuth && needsLogin) || bearerMissing ? (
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
        <PolicyOptions value={view.policy} onChange={changePolicy} disabled={busy} label={m.integrations_can_do_heading()} />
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
            // Voltar para "todos" só muda a escolha depois que o servidor apagou a lista.
            if (next === 'all' && view.projects.length > 0) void patch({ projects: [] }).then((ok) => { if (ok) setProjectsDraft(null); });
            else setSomeProjects(next === 'some');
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

      {onCopyTo ? (
        <OtherMachinesCard view={view} machines={machines} error={machinesError} busy={busy}
          onRetry={() => onRetryMachines?.()} onShare={(share) => void patch({ share })} onCopyTo={() => onCopyTo(view)} />
      ) : null}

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
  table: { borderWidth: 1, borderRadius: theme.base.radius.md, overflow: 'hidden' },
  // A primeira linha traz o fio de cima: sobe 1 para não dobrar com a borda da tabela.
  tableInner: { marginTop: -1 },
  input: { minHeight: 88, borderWidth: 1, borderRadius: theme.base.radius.sm, padding: theme.base.space[3], fontSize: theme.base.text.sm,
    textAlignVertical: 'top' },
  footer: { gap: theme.base.space[3], paddingHorizontal: theme.base.space[1] },
}));
