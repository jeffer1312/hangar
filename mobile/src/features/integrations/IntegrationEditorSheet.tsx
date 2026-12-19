import { useMemo, useState, type Dispatch, type SetStateAction } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  agentMcpEditorDraft,
  createIntegration,
  formatCommandArgs,
  hangarAppIntegrationInput,
  isUnknownIntegration,
  isValidIntegrationUrl,
  parseCommandArgs,
  parseEnvVars,
  parseHeaders,
  parseLines,
  parseScopes,
  suggestIntegrationId,
  updateIntegration,
  type AgentMcpServer,
  type AgentMcpValue,
  type CreateIntegrationInput,
  type IntegrationAuthConfig,
  type IntegrationPreset,
  type IntegrationSecretsPatch,
  type IntegrationTransportInput,
  type IntegrationView,
  type ParseEnvResult,
  type ParseHeadersResult,
  type PermissionPolicy,
  type Server,
  type UpdateIntegrationInput,
} from '@hangar/core';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { MachineSheet, Notice } from '../machines/parts';
import { Segmented } from '../config/Segmented';
import { useKept } from '../config/keptState';
import { useSettingsColors } from '../config/colors';
import { InfoNotice } from '../config/InfoNotice';
import { SetupGuideBlock } from './IntegrationRows';
import { PolicyOptions } from './IntegrationPageParts';
import { ImportedValueField } from './FoundAgentPieces';
import { integrationErrorText } from './errors';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

type TransportKind = 'remote_http' | 'local_stdio';
type AuthKind = IntegrationAuthConfig['kind'];

const SLUG_RE = /^[a-z][a-z0-9-]{0,63}$/;

function headerErrorText(res: Extract<ParseHeadersResult, { ok: false }>): string {
  if (res.reason === 'invalid_name' || res.reason === 'reserved_name') {
    return m.integrations_validation_header_name({ name: res.name ?? '' });
  }
  if (res.reason === 'invalid_value' && res.name) {
    return `${m.integrations_field_headers()}: ${res.name}`;
  }
  return m.integrations_field_headers();
}

function envErrorText(res: Extract<ParseEnvResult, { ok: false }>): string {
  return res.key ? `${m.integrations_field_env()}: ${res.key}` : m.integrations_field_env();
}

const sameList = (a: readonly string[], b: readonly string[]) =>
  a.length === b.length && a.every((v, i) => v === b[i]);

function defaultAuthForPreset(preset?: IntegrationPreset | null): AuthKind {
  switch (preset?.auth_kind) {
    case 'none': return 'none';
    case 'bearer': return 'bearer';
    case 'oauth_manual_client': return 'oauth_manual_client';
    default: return 'oauth_dcr';
  }
}

/** Preset público de URL editável aceita OAuth: a URL trocada pode apontar para um endpoint com login. */
function presetAuthChoices(preset: IntegrationPreset): AuthKind[] {
  if (preset.auth_kind === 'oauth_dcr_or_bearer') return ['oauth_dcr', 'bearer'];
  if (preset.auth_kind === 'none' && preset.url_editable) return ['none', 'oauth_dcr'];
  return [defaultAuthForPreset(preset)];
}

/** Folha para criar (preset do catálogo, customizada ou achada nos agentes) ou editar uma integração existente. */
export function IntegrationEditorSheet({
  keep,
  server,
  preset = null,
  editing = null,
  imported = null,
  existingIds,
  existingIntegrations = [],
  onClose,
  onSaved,
}: {
  /** Prefixo do keptState desta abertura: o que foi digitado (menos segredos) e a gravação em curso voltam com a tela. */
  keep: string;
  server: Server;
  preset?: IntegrationPreset | null;
  editing?: IntegrationView | null;
  /** MCP achado nos agentes: abre a criação customizada já preenchida. */
  imported?: AgentMcpServer | null;
  existingIds: string[];
  existingIntegrations?: readonly Pick<IntegrationView, 'id' | 'name' | 'can_reuse_google_credentials'>[];
  onClose: () => void;
  onSaved: (integration: IntegrationView, opts: { isNew: boolean }) => void;
}) {
  const [draft] = useState(() => (!editing && !preset && imported ? agentMcpEditorDraft(imported) : null));
  const initialSlug = useMemo(
    () => (editing ? editing.id : preset ? suggestIntegrationId(preset.id, existingIds) : draft?.id ?? ''),
    [editing, preset, existingIds, draft],
  );
  // Comando achado vale como o salvo: sem edição, o vetor do agente vai inteiro, sem passar pelo texto.
  const [originalCommand] = useState<string[] | null>(() => (
    editing?.transport.kind === 'local_stdio'
      ? editing.transport.command
      : draft?.transport === 'local_stdio' ? draft.command : null
  ));
  const [initialCommandText] = useState(() => (
    originalCommand ? formatCommandArgs(originalCommand) : ''
  ));
  // Segredos (cabeçalhos, variáveis, client secret, token e os valores achados no agente) ficam no useState e
  // somem com a tela; o resto volta com ela.
  const kept = (field: string) => `${keep}:${field}`;
  const [id, setId] = useKept(kept('id'), initialSlug);
  const [name, setName] = useKept(kept('name'), editing?.name ?? preset?.name ?? draft?.name ?? '');
  const [transportKind, setTransportKind] = useKept<TransportKind>(kept('transport'),
    editing ? (editing.transport.kind === 'local_stdio' ? 'local_stdio' : 'remote_http') : draft?.transport ?? 'remote_http',
  );
  const [url, setUrl] = useKept(kept('url'),
    editing?.transport.kind === 'remote_http' ? editing.transport.url : preset?.url ?? draft?.url ?? '',
  );
  const [headersText, setHeadersText] = useState('');
  const [commandText, setCommandText] = useKept(kept('command'), initialCommandText);
  const [cwd, setCwd] = useKept(kept('cwd'),
    editing?.transport.kind === 'local_stdio' ? editing.transport.cwd ?? '' : draft?.cwd ?? '',
  );
  const [envText, setEnvText] = useState('');
  const [importedValues, setImportedValues] = useState<AgentMcpValue[]>(() => draft?.values ?? []);

  // Cloudflare criada antes do preset público, ainda na URL padrão: a edição já propõe "Sem autenticação".
  const [initialAuthKind] = useState<AuthKind>(() => {
    if (!editing) return draft ? draft.auth : defaultAuthForPreset(preset);
    const publicDefault = preset?.auth_kind === 'none'
      && editing.transport.kind === 'remote_http'
      && editing.transport.url === preset.url;
    return publicDefault && editing.auth.kind === 'oauth_dcr' ? 'none' : editing.auth.kind;
  });
  const [authKind, setAuthKind] = useKept<AuthKind>(kept('auth'), initialAuthKind);
  const [clientId, setClientId] = useKept(kept('clientId'),
    editing?.auth.kind === 'oauth_manual_client' ? editing.auth.client_id : draft?.clientId ?? '',
  );
  const [clientSecret, setClientSecret] = useState('');
  const [reuseGoogleCredentialsFrom, setReuseGoogleCredentialsFrom] = useKept<string | null>(kept('reuseGoogle'), null);
  const [originalScopes] = useState<string[] | null>(() => (
    editing?.auth.kind === 'oauth_manual_client' ? editing.auth.scopes : null
  ));
  const [initialScopesText] = useState(() => (
    originalScopes ? originalScopes.join(' ') : preset?.default_scopes.join(' ') ?? ''
  ));
  const [scopesText, setScopesText] = useKept(kept('scopes'), initialScopesText);
  const [bearerToken, setBearerToken] = useState(draft?.bearer?.value ?? '');

  const [policy, setPolicy] = useKept<PermissionPolicy>(kept('policy'), editing?.policy ?? 'read_free_ask_write');
  const [pinned, setPinned] = useKept<boolean>(kept('pinned'), editing?.pinned ?? false);
  const [projectsText, setProjectsText] = useKept(kept('projects'), (editing?.projects ?? []).join('\n'));
  const [removedHeaders, setRemovedHeaders] = useKept<string[]>(kept('removedHeaders'), []);
  const [removedEnvKeys, setRemovedEnvKeys] = useKept<string[]>(kept('removedEnv'), []);
  const [busy, setBusy] = useKept(kept('busy'), false);
  const [validationError, setValidationError] = useKept(kept('validation'), '');
  const [apiError, setApiError] = useKept(kept('apiError'), '');

  const clearValidation = () => setValidationError((cur) => (cur ? '' : cur));

  const existingHeaderNames = useMemo(
    () => (editing?.transport.kind === 'remote_http' ? editing.transport.header_names : []),
    [editing],
  );
  const existingEnvKeys = useMemo(
    () => (editing?.transport.kind === 'local_stdio' ? editing.transport.env_keys : []),
    [editing],
  );

  const toggleRemoved = (setter: Dispatch<SetStateAction<string[]>>, key: string) => {
    haptic.selection();
    clearValidation();
    setter((cur) => (cur.includes(key) ? cur.filter((item) => item !== key) : [...cur, key]));
  };

  const isPreset = !!preset;
  const hangarAppNew = !editing && preset?.auth_kind === 'oauth_hangar_app';
  // A conexão do app do Hangar vem do preset (nativa ou o MCP remoto do Google; o servidor não aceita a nativa sem
  // ele): editar só mexe no resto.
  const fixedConnection = !!editing && (editing.auth.kind === 'oauth_hangar_app' || isUnknownIntegration(editing));
  const urlEditable = isPreset ? preset.url_editable : true;
  const authChoices: AuthKind[] = isPreset
    ? presetAuthChoices(preset)
    : transportKind === 'local_stdio'
      ? ['none']
      : ['oauth_dcr', 'oauth_manual_client', 'bearer', 'none'];

  const effectiveAuth: AuthKind = authChoices.includes(authKind) ? authKind : authChoices[0];
  const isOAuth = effectiveAuth === 'oauth_dcr' || effectiveAuth === 'oauth_manual_client';
  const googleCredentialSources = !editing
    && preset?.auth_kind === 'oauth_manual_client'
    && !preset.url_editable
    && ['google-gmail', 'google-drive', 'google-calendar'].includes(preset.id)
    ? existingIntegrations.filter((item) => item.can_reuse_google_credentials === true)
    : [];
  const googleCredentialSourceMissing = reuseGoogleCredentialsFrom !== null
    && !googleCredentialSources.some((item) => item.id === reuseGoogleCredentialsFrom);

  const selectGoogleCredentials = (source: string | null) => {
    haptic.selection();
    clearValidation();
    setApiError('');
    setReuseGoogleCredentialsFrom(source);
  };

  const authLabel = (kind: AuthKind): string => {
    switch (kind) {
      case 'oauth_dcr': return m.integrations_auth_oauth_dcr();
      case 'oauth_manual_client': return m.integrations_auth_oauth_manual();
      case 'bearer': return m.integrations_auth_bearer();
      case 'none': return m.integrations_auth_none();
      case 'oauth_hangar_app': return m.integrations_auth_hangar_app();
    }
  };

  const keptHeaders = existingHeaderNames.filter((h) => !removedHeaders.includes(h));
  const keptEnvKeys = existingEnvKeys.filter((k) => !removedEnvKeys.includes(k));
  const commandUnchanged = !!originalCommand && commandText.trim() === initialCommandText.trim();
  const scopesUnchanged = !!originalScopes && scopesText === initialScopesText;
  // Valores achados entram como linhas dos campos de texto: mesma validação e mesmo envio de hoje.
  // Vazio a digitar de novo não vai: segredo vazio não serve, como o token em branco.
  const importedShown = !!draft && draft.transport === transportKind && importedValues.length > 0;
  const importedLines = importedShown
    ? importedValues
      .filter((v) => v.value !== '' || (transportKind === 'local_stdio' && !v.to_enter))
      .map((v) => (transportKind === 'remote_http' ? `${v.name}: ${v.value}` : `${v.name}=${v.value}`))
    : [];
  const headersSource = transportKind === 'remote_http' ? [...importedLines, headersText].join('\n') : headersText;
  const envSource = transportKind === 'local_stdio' ? [...importedLines, envText].join('\n') : envText;

  const validate = (): string | null => {
    if (!editing && !SLUG_RE.test(id.trim())) return m.integrations_validation_id();
    if (!name.trim()) return m.integrations_validation_name();
    if (fixedConnection) return null;
    if (transportKind === 'remote_http') {
      const urlCheck = isValidIntegrationUrl(url, {
        hasAuthOrHeaders: effectiveAuth !== 'none' || keptHeaders.length > 0,
      });
      if (!urlCheck.valid) {
        return urlCheck.insecure ? m.integrations_validation_url_insecure() : m.integrations_validation_url();
      }
      const headersResult = parseHeaders(headersSource);
      if (!headersResult.ok) return headerErrorText(headersResult);
      if (headersResult.names.length > 0) {
        const withNewHeaders = isValidIntegrationUrl(url, { hasAuthOrHeaders: true });
        if (!withNewHeaders.valid) {
          return withNewHeaders.insecure ? m.integrations_validation_url_insecure() : m.integrations_validation_url();
        }
      }
    } else {
      if (commandUnchanged) {
        if (originalCommand.length === 0) return m.integrations_validation_command();
      } else {
        const parsedCmd = parseCommandArgs(commandText);
        if (!parsedCmd.ok) return m.integrations_validation_command_quotes();
        if (parsedCmd.args.length === 0) return m.integrations_validation_command();
      }
      const envResult = parseEnvVars(envSource);
      if (!envResult.ok) return envErrorText(envResult);
    }
    if (effectiveAuth === 'oauth_manual_client' && !reuseGoogleCredentialsFrom && !clientId.trim()) {
      return m.integrations_validation_client_id();
    }
    return null;
  };

  const submit = async () => {
    if (busy || googleCredentialSourceMissing) return;
    const invalid = validate();
    if (invalid) {
      setValidationError(invalid);
      haptic.error();
      return;
    }

    const parsedHeaders = transportKind === 'remote_http'
      ? parseHeaders(headersSource)
      : { ok: true as const, names: [], map: Object.create(null) as Record<string, string> };
    if (!parsedHeaders.ok) {
      setValidationError(headerErrorText(parsedHeaders));
      haptic.error();
      return;
    }
    const parsedEnv = transportKind === 'local_stdio'
      ? parseEnvVars(envSource)
      : { ok: true as const, keys: [], map: Object.create(null) as Record<string, string> };
    if (!parsedEnv.ok) {
      setValidationError(envErrorText(parsedEnv));
      haptic.error();
      return;
    }

    let nextCommand: string[] = [];
    if (transportKind === 'local_stdio') {
      if (commandUnchanged && originalCommand) {
        // Preserva o vetor salvo quando só cwd ou env mudaram sem editar o comando.
        nextCommand = originalCommand;
      } else {
        const parsedCmd = parseCommandArgs(commandText);
        if (!parsedCmd.ok) {
          setValidationError(m.integrations_validation_command_quotes());
          haptic.error();
          return;
        }
        nextCommand = parsedCmd.args;
      }
    }

    setBusy(true);
    setValidationError('');
    setApiError('');
    try {
      const transport: IntegrationTransportInput = transportKind === 'remote_http'
        ? {
          kind: 'remote_http',
          url: url.trim(),
          header_names: Array.from(new Set([...keptHeaders, ...parsedHeaders.names])),
        }
        : {
          kind: 'local_stdio',
          command: nextCommand,
          cwd: cwd.trim() || null,
          env_keys: Array.from(new Set([...keptEnvKeys, ...parsedEnv.keys])),
        };

      const auth: IntegrationAuthConfig = effectiveAuth === 'oauth_manual_client'
        ? {
          kind: 'oauth_manual_client',
          client_id: reuseGoogleCredentialsFrom ? '' : clientId.trim(),
          // Preserva o vetor original enquanto o campo não for editado (tokens OAuth podem conter vírgula).
          scopes: scopesUnchanged ? originalScopes : parseScopes(scopesText),
        }
        : effectiveAuth === 'oauth_dcr'
          ? { kind: 'oauth_dcr' }
          : effectiveAuth === 'bearer'
            ? { kind: 'bearer' }
            : { kind: 'none' };

      const secrets: IntegrationSecretsPatch = {};
      if (effectiveAuth === 'bearer' && bearerToken.trim()) {
        secrets.bearer_token = bearerToken.trim();
      }
      if (effectiveAuth === 'oauth_manual_client' && !reuseGoogleCredentialsFrom && clientSecret.trim()) {
        secrets.oauth_client_secret = clientSecret.trim();
      }
      if (transportKind === 'remote_http') {
        const headersPatch = Object.create(null) as Record<string, string | null>;
        for (const removed of removedHeaders) headersPatch[removed] = null;
        for (const [k, v] of Object.entries(parsedHeaders.map)) headersPatch[k] = v;
        if (Object.keys(headersPatch).length > 0) secrets.headers = headersPatch;
      }
      if (transportKind === 'local_stdio') {
        const envPatch = Object.create(null) as Record<string, string | null>;
        for (const removed of removedEnvKeys) envPatch[removed] = null;
        for (const [k, v] of Object.entries(parsedEnv.map)) envPatch[k] = v;
        if (Object.keys(envPatch).length > 0) secrets.env = envPatch;
      }
      const hasSecrets = Object.keys(secrets).length > 0;
      const projects = parseLines(projectsText);

      if (editing) {
        const transportChanged = editing.transport.kind !== transport.kind
          || (editing.transport.kind === 'remote_http' && transport.kind === 'remote_http'
            && (transport.url !== editing.transport.url
              || !sameList(transport.header_names ?? [], editing.transport.header_names)))
          || (editing.transport.kind === 'local_stdio' && transport.kind === 'local_stdio'
            && (!sameList(transport.command, editing.transport.command)
              || (transport.cwd ?? null) !== (editing.transport.cwd ?? null)
              || !sameList(transport.env_keys ?? [], editing.transport.env_keys)));

        const settings: UpdateIntegrationInput = {
          name: name.trim(),
          // Enviar política e projetos só quando alterados evita regravar valores mais recentes do servidor.
          ...(policy !== editing.policy ? { policy } : {}),
          pinned,
          ...(sameList(projects, editing.projects) ? {} : { projects }),
        };
        const patch: UpdateIntegrationInput = fixedConnection ? settings : {
          ...settings,
          // Omitir transporte inalterado evita invalidar sessões ou aprovações no servidor.
          ...(transportChanged ? { transport } : {}),
          auth,
          ...(hasSecrets ? { secrets } : {}),
        };
        const updated = await updateIntegration(server, editing.id, patch);
        toast.ok(m.integrations_saved());
        onSaved(updated, { isNew: false });
        onClose();
      } else {
        const body: CreateIntegrationInput = {
          id: id.trim(),
          name: name.trim(),
          preset: preset?.id ?? null,
          transport,
          auth,
          policy,
          pinned,
          projects,
          ...(reuseGoogleCredentialsFrom ? { reuse_google_credentials_from: reuseGoogleCredentialsFrom } : {}),
          ...(hasSecrets ? { secrets } : {}),
        };
        const created = await createIntegration(server, body);
        toast.ok(m.integrations_created());
        onSaved(created, { isNew: true });
        onClose();
      }
    } catch (e) {
      setApiError(integrationErrorText(e));
      haptic.error();
    } finally {
      setBusy(false);
    }
  };

  const title = editing ? editing.name : preset ? preset.name : draft ? m.integrations_found_add() : m.integrations_add_custom();

  // App do Hangar: Client ID e endereços vêm do preset; a pessoa só confirma e vai ao login.
  const connectHangarApp = async () => {
    if (busy || !preset) return;
    const input = hangarAppIntegrationInput(preset, initialSlug);
    if (!input) {
      setApiError(m.integrations_unknown_kind());
      haptic.error();
      return;
    }
    setBusy(true);
    setApiError('');
    try {
      const created = await createIntegration(server, input);
      toast.ok(m.integrations_created());
      onSaved(created, { isNew: true });
      onClose();
    } catch (e) {
      setApiError(integrationErrorText(e));
      haptic.error();
    } finally {
      setBusy(false);
    }
  };

  if (hangarAppNew) {
    return (
      <MachineSheet title={title} onClose={onClose}>
        {preset?.id === 'slack-app' ? <InfoNotice text={m.integrations_slack_app_warning()} /> : null}
        <Notice text={apiError} error />
        <MachineGroup>
          <MachineRow
            title={busy ? m.integrations_saving() : m.integrations_connect()}
            action
            disabled={busy}
            onPress={() => void connectHangarApp()}
          />
          <MachineRow title={m.integrations_cancel()} disabled={busy} onPress={onClose} />
        </MachineGroup>
      </MachineSheet>
    );
  }

  const nameField = (
    <MachineField
      label={m.integrations_field_name()}
      value={name}
      onChangeText={(t) => {
        clearValidation();
        setName(t);
      }}
      editable={!busy}
      autoCapitalize="words"
      placeholder={m.integrations_field_name_placeholder()}
    />
  );
  // Nome, política, fixar e projetos: o que a conexão fixa ainda deixa editar.
  const settingsRows = (
    <>
      <MachineHelp>{m.integrations_field_policy()}</MachineHelp>
      <PolicyOptions value={policy} onChange={setPolicy} disabled={busy} label={m.integrations_field_policy()} />

      <MachineGroup>
        <MachineRow
          title={m.integrations_field_pinned()}
          description={m.integrations_field_pinned_hint()}
          value={pinned ? m.integrations_yes() : m.integrations_no()}
          checked={pinned}
          disabled={busy}
          onPress={() => {
            haptic.selection();
            setPinned((v) => !v);
          }}
        />
        <MachineField
          label={m.integrations_field_projects()}
          value={projectsText}
          onChangeText={setProjectsText}
          editable={!busy}
          stacked
          multiline
          placeholder={m.integrations_projects_all()}
        />
      </MachineGroup>
      <MachineHelp>{m.integrations_field_projects_hint()}</MachineHelp>

      <Notice text={googleCredentialSourceMissing ? m.integrations_google_credentials_unavailable() : validationError || apiError} error />

      <MachineGroup>
        <MachineRow
          title={busy ? m.integrations_saving() : editing ? m.integrations_save() : isOAuth ? m.integrations_connect() : m.integrations_save()}
          action
          disabled={busy || googleCredentialSourceMissing}
          onPress={() => void submit()}
        />
        <MachineRow title={m.integrations_cancel()} disabled={busy} onPress={onClose} />
      </MachineGroup>
    </>
  );

  // Conexão que vem do preset (app do Hangar) ou de tipo que este app não conhece: só o resto muda.
  if (fixedConnection) {
    return (
      <MachineSheet title={title} onClose={onClose}>
        <MachineGroup>{nameField}</MachineGroup>
        {settingsRows}
      </MachineSheet>
    );
  }

  return (
    <MachineSheet title={title} onClose={onClose}>
      {draft ? <MachineHelp>{draft.from}</MachineHelp> : null}
      {draft?.dropped ? <MachineHelp>{draft.dropped}</MachineHelp> : null}
      {preset?.setup_guide ? (
        <>
          <MachineHelp>{m.integrations_setup_guide_title()}</MachineHelp>
          <SetupGuideBlock guide={preset.setup_guide} />
        </>
      ) : null}

      <MachineGroup>
        {!editing ? (
          <MachineField
            label={m.integrations_field_id()}
            value={id}
            onChangeText={(t) => {
              clearValidation();
              setId(t.toLowerCase());
            }}
            editable={!busy}
            placeholder={preset?.id ?? 'gmail-pessoal'}
          />
        ) : null}
        {nameField}
      </MachineGroup>
      {!editing ? <MachineHelp>{m.integrations_field_id_hint()}</MachineHelp> : null}

      {!isPreset && !editing?.preset ? (
        <>
          <MachineHelp>{m.integrations_field_transport()}</MachineHelp>
          <Segmented<TransportKind>
            label={m.integrations_field_transport()}
            value={transportKind}
            disabled={busy}
            minHeight={44}
            onChange={(next) => {
              haptic.selection();
              clearValidation();
              setTransportKind(next);
            }}
            options={[
              { v: 'remote_http', label: m.integrations_transport_remote() },
              { v: 'local_stdio', label: m.integrations_transport_local() },
            ]}
          />
        </>
      ) : null}

      {transportKind === 'remote_http' ? (
        <MachineGroup>
          <MachineField
            label={m.integrations_field_url()}
            value={url}
            onChangeText={(t) => {
              clearValidation();
              setUrl(t);
            }}
            editable={!busy && urlEditable}
            keyboardType="url"
            placeholder="https://..."
          />
          <MachineField
            label={m.integrations_field_headers()}
            value={headersText}
            onChangeText={(t) => {
              clearValidation();
              setHeadersText(t);
            }}
            editable={!busy}
            stacked
            multiline
            placeholder="X-Workspace: meu-id"
          />
        </MachineGroup>
      ) : (
        <MachineGroup>
          <MachineField
            label={m.integrations_field_command()}
            value={commandText}
            onChangeText={(t) => {
              clearValidation();
              setCommandText(t);
            }}
            editable={!busy}
            stacked
            multiline
            placeholder="npx -y @modelcontextprotocol/server-filesystem"
          />
          <MachineField
            label={m.integrations_field_cwd()}
            value={cwd}
            onChangeText={setCwd}
            editable={!busy}
            placeholder={m.integrations_optional()}
          />
          <MachineField
            label={m.integrations_field_env()}
            value={envText}
            onChangeText={(t) => {
              clearValidation();
              setEnvText(t);
            }}
            editable={!busy}
            stacked
            multiline
            placeholder="API_TOKEN=..."
          />
        </MachineGroup>
      )}
      {transportKind === 'local_stdio' ? (
        <MachineHelp>{`${m.integrations_field_command_hint()} · ${m.integrations_field_env_hint()}`}</MachineHelp>
      ) : null}
      {importedShown ? (
        <>
          <MachineHelp>{transportKind === 'remote_http' ? m.integrations_found_headers_heading() : m.integrations_found_env_heading()}</MachineHelp>
          <MachineGroup>
            {importedValues.map((entry, idx) => (
              <ImportedValueField
                key={entry.name}
                entry={entry}
                disabled={busy}
                onChangeText={(value) => {
                  clearValidation();
                  setImportedValues((cur) => cur.map((item, i) => (i === idx ? { ...item, value } : item)));
                }}
              />
            ))}
          </MachineGroup>
        </>
      ) : null}
      {editing && transportKind === 'remote_http' && existingHeaderNames.length > 0 ? (
        <MachineGroup>
          {existingHeaderNames.map((headerName) => (
            <ExistingSecretRow
              key={headerName}
              name={headerName}
              marked={removedHeaders.includes(headerName)}
              disabled={busy}
              onToggle={() => toggleRemoved(setRemovedHeaders, headerName)}
            />
          ))}
        </MachineGroup>
      ) : null}
      {editing && transportKind === 'local_stdio' && existingEnvKeys.length > 0 ? (
        <MachineGroup>
          {existingEnvKeys.map((envKey) => (
            <ExistingSecretRow
              key={envKey}
              name={envKey}
              marked={removedEnvKeys.includes(envKey)}
              disabled={busy}
              onToggle={() => toggleRemoved(setRemovedEnvKeys, envKey)}
            />
          ))}
        </MachineGroup>
      ) : null}

      <MachineHelp>{m.integrations_field_auth()}</MachineHelp>
      <MachineGroup>
        {authChoices.map((kind) => (
          <MachineRow
            key={kind}
            title={authLabel(kind)}
            selected={effectiveAuth === kind}
            disabled={busy || authChoices.length === 1}
            onPress={() => {
              if (authChoices.length > 1) {
                haptic.selection();
                clearValidation();
                setAuthKind(kind);
              }
            }}
          />
        ))}
      </MachineGroup>
      {draft?.oauthAgain && effectiveAuth === 'oauth_dcr' ? <FoundWarning text={m.integrations_found_oauth_again()} /> : null}

      {googleCredentialSources.length > 0 || googleCredentialSourceMissing ? (
        <>
          <MachineHelp>{m.integrations_google_credential_source()}</MachineHelp>
          <MachineGroup>
            <MachineRow
              title={m.integrations_google_credential_manual()}
              selected={reuseGoogleCredentialsFrom === null}
              disabled={busy}
              onPress={() => selectGoogleCredentials(null)}
            />
            {googleCredentialSources.map((source) => (
              <MachineRow
                key={source.id}
                title={source.name}
                accessibilityLabel={`${source.name} (${source.id})`}
                description={source.id}
                selected={reuseGoogleCredentialsFrom === source.id}
                disabled={busy}
                onPress={() => selectGoogleCredentials(source.id)}
              />
            ))}
          </MachineGroup>
        </>
      ) : null}

      {effectiveAuth === 'oauth_manual_client' ? (
        <MachineGroup>
          {!reuseGoogleCredentialsFrom ? (
            <>
              <MachineField
                label={m.integrations_field_client_id()}
                value={clientId}
                onChangeText={(t) => {
                  clearValidation();
                  setClientId(t);
                }}
                editable={!busy}
              />
              <MachineField
                label={m.integrations_field_client_secret()}
                value={clientSecret}
                onChangeText={setClientSecret}
                editable={!busy}
                secureTextEntry
                autoComplete="off"
                textContentType="none"
                placeholder={editing ? m.integrations_secret_kept_hint() : m.integrations_optional()}
              />
            </>
          ) : null}
          <MachineField
            label={m.integrations_field_scopes()}
            value={scopesText}
            onChangeText={setScopesText}
            editable={!busy}
            placeholder={m.integrations_optional()}
          />
        </MachineGroup>
      ) : null}

      {effectiveAuth === 'bearer' ? (
        <MachineGroup>
          <MachineField
            label={m.integrations_field_bearer()}
            value={bearerToken}
            onChangeText={setBearerToken}
            editable={!busy}
            secureTextEntry
            autoComplete="off"
            textContentType="none"
            placeholder={editing ? m.integrations_secret_kept_hint() : undefined}
          />
        </MachineGroup>
      ) : null}
      {effectiveAuth === 'bearer' && draft?.bearer?.to_enter && !bearerToken ? (
        <FoundWarning text={m.integrations_found_enter_again()} />
      ) : null}

      {settingsRows}
    </MachineSheet>
  );
}

/** Aviso do que não veio do agente: a pessoa precisa agir antes de salvar. */
function FoundWarning({ text }: { text: string }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.foundWarning, { color: theme.tokens.status.warning }]}>{text}</Text>;
}

function ExistingSecretRow({
  name,
  marked,
  disabled,
  onToggle,
}: {
  name: string;
  marked: boolean;
  disabled: boolean;
  onToggle: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const actionLabel = marked ? m.native_server_undo() : m.integrations_remove();
  const actionTone = marked ? c.text : theme.tokens.status.error;
  return (
    <View style={[styles.secretRow, { borderTopColor: c.border }]}>
      <View style={styles.secretInfo}>
        <Text style={[styles.secretName, { color: marked ? c.muted : c.text }]}>{name}</Text>
        <Text style={[styles.secretHint, { color: marked ? theme.tokens.status.error : c.muted }]}>
          {marked ? m.native_server_remove_on_save() : m.integrations_secret_kept_hint()}
        </Text>
      </View>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={`${actionLabel} ${name}`}
        accessibilityState={{ disabled }}
        disabled={disabled}
        onPress={onToggle}
        style={({ pressed }) => [
          styles.secretAction,
          {
            borderColor: c.borderStrong,
            backgroundColor: pressed ? c.hover : 'transparent',
            opacity: disabled ? 0.5 : 1,
          },
        ]}
      >
        <Icon name={marked ? 'RotateCcw' : 'Trash2'} size={14} color={actionTone} />
        <Text style={[styles.secretActionText, { color: actionTone }]}>{actionLabel}</Text>
      </Pressable>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  secretRow: {
    minHeight: 56,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[3],
    borderTopWidth: 1,
  },
  secretInfo: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  secretName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  secretHint: { fontSize: theme.base.text.xs, lineHeight: 18 },
  secretAction: {
    minHeight: 44,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    paddingHorizontal: theme.base.space[3],
    borderWidth: 1,
    borderRadius: theme.base.radius.sm,
  },
  secretActionText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  foundWarning: { paddingHorizontal: theme.base.space[4], fontSize: theme.base.text.xs, lineHeight: 19 },
}));
