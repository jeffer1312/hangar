import { afterEach, describe, expect, it, vi } from 'vitest';
import * as m from './paraglide/messages';
import {
  RESERVED_HTTP_HEADERS,
  agentMcpEditorDraft,
  agentMcpSourcesSummary,
  answerIntegrationApproval,
  canAddAgentMcpServer,
  keepSameAgentMcpScan,
  listAgentMcpServers,
  cancelIntegrationApproval,
  createIntegration,
  deleteIntegration,
  formatCommandArgs,
  hangarAppIntegrationInput,
  isGoogleHangarApp,
  presetIntegrationInput,
  isUnknownIntegration,
  isUnreadableIntegration,
  unknownIntegrationText,
  integrationFailureText,
  supportsIntegrationOAuth,
  isValidHeaderName,
  isValidIntegrationUrl,
  listCatalog,
  listIntegrationTools,
  listIntegrations,
  openIntegrationOAuthOnDesktop,
  parseCommandArgs,
  parseEnvVars,
  parseHeaders,
  parseIntegrationApprovalEvent,
  parseLines,
  parseScopes,
  resolveMobilePublicBaseUrl,
  startIntegrationOAuth,
  testIntegration,
  updateIntegration,
  type AgentMcpServer,
  type IntegrationApprovalRequest,
  type IntegrationPreset,
  type IntegrationToolSummary,
  type IntegrationView,
  type RemoteIntegration,
  type RemoteMachine,
  copyIntegration,
  copyIntegrationHere,
  copyRecordText,
  copyResultOk,
  copyResultText,
  hasLoginCopy,
  integrationIsLocalOnly,
  integrationRotatesToken,
  listRemoteIntegrations,
  remoteIntegrationPill,
  remoteMachineStatusText,
  setRemoteHidden,
  shareIncludes,
  toggleShare,
} from './integrations';
import {
  catalogCategories,
  catalogGridPresets,
  googleCardPresets,
  groupIntegrations,
  integrationNeedsAttention,
  presetConnection,
  presetGroup,
  suggestIntegrationId,
  youtubeThumbnailUrl,
  youtubeVideoId,
} from './integrations';

const server = { id: 'a', label: 'Servidor A', baseUrl: 'https://a.test', token: 'token-a' };

const sampleView = (): IntegrationView => ({
  id: 'gmail-pessoal',
  name: 'Gmail Pessoal',
  preset: 'google-gmail',
  enabled: true,
  transport: { kind: 'remote_http', url: 'https://gmailmcp.googleapis.com/mcp/v1', header_names: [] },
  auth: { kind: 'oauth_manual_client', client_id: 'cid-1', scopes: ['https://www.googleapis.com/auth/gmail.readonly'] },
  policy: 'read_free_ask_write',
  pinned: false,
  projects: [],
  allowed_tools: [],
  created_at: 1000,
  updated_at: 1000,
  status: 'auth_required',
});

const sampleTool = (): IntegrationToolSummary => ({
  name: 'list_messages',
  description: 'Lista e-mails',
  input_schema: { type: 'object' },
  read_only_hint: true,
  effective_access: 'read',
});

const sampleCard = (extra: Partial<IntegrationApprovalRequest> = {}): IntegrationApprovalRequest => ({
  id: 'req-1',
  interaction_id: 'int-1',
  origin: 'pc::sessao-1',
  integration_id: 'github',
  integration_name: 'GitHub',
  tool: 'create_issue',
  arguments_preview: '{"title":"Bug"}',
  reason: 'Abrir issue',
  expires_at: 9999999,
  ...extra,
});

afterEach(() => vi.restoreAllMocks());

describe('clientes HTTP de integrações', () => {
  it('listCatalog busca presets do catálogo', async () => {
    const preset: IntegrationPreset = {
      id: 'notion',
      name: 'Notion',
      category: 'productivity',
      description: 'Páginas e bases',
      url: 'https://mcp.notion.com/mcp',
      url_editable: false,
      auth_kind: 'oauth_dcr',
      default_scopes: [],
      requires_loopback_redirect: false,
      setup_guide: null,
    };
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(new Response(JSON.stringify({ presets: [preset] })));
    await expect(listCatalog(server)).resolves.toEqual([preset]);
    expect(fetchMock.mock.calls[0][0]).toBe('https://a.test/api/integrations/catalog');
    expect(fetchMock.mock.calls[0][1]?.method ?? 'GET').toBe('GET');
  });

  it('listIntegrations, createIntegration, updateIntegration e deleteIntegration respeitam rotas, corpo e prazo de keyring', async () => {
    const view = sampleView();
    const timeout = vi.spyOn(AbortSignal, 'timeout');
    const fetchMock = vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(new Response(JSON.stringify({ integrations: [view] })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ integration: view }), { status: 201 }))
      .mockResolvedValueOnce(new Response(JSON.stringify({ integration: { ...view, pinned: true } })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ ok: true, id: 'a/b c' })));

    await expect(listIntegrations(server)).resolves.toEqual([view]);
    expect(fetchMock.mock.calls[0][0]).toBe('https://a.test/api/integrations');

    const created = await createIntegration(server, {
      id: view.id,
      name: view.name,
      preset: view.preset,
      transport: { kind: 'remote_http', url: 'https://gmailmcp.googleapis.com/mcp/v1' },
      auth: view.auth,
      secrets: { oauth_client_secret: 'sec-1' },
    });
    expect(created).toEqual(view);
    expect(fetchMock.mock.calls[1][1]?.method).toBe('POST');
    expect(JSON.parse(String(fetchMock.mock.calls[1][1]?.body))).toMatchObject({
      id: view.id,
      secrets: { oauth_client_secret: 'sec-1' },
    });

    const updated = await updateIntegration(server, 'a/b c', { pinned: true });
    expect(updated.pinned).toBe(true);
    expect(fetchMock.mock.calls[2][0]).toBe('https://a.test/api/integrations/a%2Fb%20c');
    expect(fetchMock.mock.calls[2][1]?.method).toBe('PATCH');

    await expect(deleteIntegration(server, 'a/b c')).resolves.toEqual({ ok: true, id: 'a/b c' });
    expect(fetchMock.mock.calls[3][0]).toBe('https://a.test/api/integrations/a%2Fb%20c');
    expect(fetchMock.mock.calls[3][1]?.method).toBe('DELETE');
    expect(timeout).toHaveBeenCalledWith(45_000);
  });

  it('startIntegrationOAuth e openIntegrationOAuthOnDesktop atendem mobile open_url e handoff_desktop', async () => {
    const handoff = {
      mode: 'handoff_desktop' as const,
      authorize_url: 'https://accounts.google.com/o/oauth2/v2/auth?state=abc',
      redirect_uri: 'http://127.0.0.1:8765/api/integrations/oauth/callback',
      reason: 'este provedor exige redirecionamento em localhost',
    };
    const fetchMock = vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(new Response(JSON.stringify(handoff)))
      .mockResolvedValueOnce(new Response(JSON.stringify({ ok: true })));

    await expect(startIntegrationOAuth(server, 'gmail-pessoal', {
      origin_client: 'mobile',
      public_base_url: 'https://a.test',
    })).resolves.toEqual(handoff);
    expect(fetchMock.mock.calls[0][0]).toBe('https://a.test/api/integrations/gmail-pessoal/oauth/start');
    expect(JSON.parse(String(fetchMock.mock.calls[0][1]?.body))).toEqual({
      origin_client: 'mobile',
      public_base_url: 'https://a.test',
    });

    await expect(openIntegrationOAuthOnDesktop(server, 'gmail-pessoal', handoff.authorize_url)).resolves.toEqual({ ok: true });
    expect(fetchMock.mock.calls[1][0]).toBe('https://a.test/api/integrations/gmail-pessoal/oauth/open-on-desktop');
    expect(JSON.parse(String(fetchMock.mock.calls[1][1]?.body))).toEqual({ authorize_url: handoff.authorize_url });
  });

  it('testIntegration trata 200 e 424 auth_required/auth_expired sem perder falhas reais', async () => {
    const tool = sampleTool();
    vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(new Response(JSON.stringify({ status: 'ready', tools: [tool] })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ detail: { code: 'auth_required', params: {}, msg: 'precisa autenticar' } }), { status: 424 }))
      .mockResolvedValueOnce(new Response(JSON.stringify({ detail: { code: 'auth_expired', params: {}, msg: 'token expirado' } }), { status: 424 }))
      .mockResolvedValueOnce(new Response(JSON.stringify({ detail: { code: 'integration_disabled', params: {}, msg: 'desabilitada' } }), { status: 409 }));

    await expect(testIntegration(server, 'notion')).resolves.toEqual({ status: 'ready', tools: [tool], account_label: null });
    await expect(testIntegration(server, 'notion')).resolves.toEqual({ status: 'auth_required', tools: [], reason: 'precisa autenticar' });
    await expect(testIntegration(server, 'notion')).resolves.toEqual({ status: 'auth_expired', tools: [], reason: 'token expirado' });
    await expect(testIntegration(server, 'notion')).rejects.toMatchObject({ status: 409, code: 'integration_disabled' });
  });

  it('listIntegrationTools, answerIntegrationApproval e cancelIntegrationApproval usam os caminhos corretos', async () => {
    const tool = sampleTool();
    const fetchMock = vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(new Response(JSON.stringify({ tools: [tool] })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ ok: true, decision: 'allow_always' })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ ok: true })));

    await expect(listIntegrationTools(server, 'notion')).resolves.toEqual([tool]);
    expect(fetchMock.mock.calls[0][0]).toBe('https://a.test/api/integrations/notion/tools');

    await expect(answerIntegrationApproval(server, 'req-1', { interaction_id: 'int-1', decision: 'allow_always' })).resolves.toEqual({
      ok: true,
      decision: 'allow_always',
    });
    expect(fetchMock.mock.calls[1][0]).toBe('https://a.test/api/integrations/approvals/req-1');
    expect(JSON.parse(String(fetchMock.mock.calls[1][1]?.body))).toEqual({
      interaction_id: 'int-1',
      decision: 'allow_always',
    });

    await expect(cancelIntegrationApproval(server, 'req-1')).resolves.toEqual({ ok: true });
    expect(fetchMock.mock.calls[2][0]).toBe('https://a.test/api/integrations/approvals/req-1');
    expect(fetchMock.mock.calls[2][1]?.method).toBe('DELETE');
  });
});

describe('resolveMobilePublicBaseUrl', () => {
  it('escolhe remote HTTPS antes de connect e baseUrl HTTPS e ignora URLs HTTP ou inválidas', () => {
    expect(resolveMobilePublicBaseUrl({
      baseUrl: 'https://base.example.com/',
      remote: { url: 'https://tail.ts.net/', id: 'pc' },
      connect: { url: 'https://pc1.acme.hangar.dev.br/', id: 'pc' },
    })).toBe('https://tail.ts.net');

    expect(resolveMobilePublicBaseUrl({
      baseUrl: 'http://192.168.1.5:8765',
      connect: { url: 'https://pc1.acme.hangar.dev.br/' },
    })).toBe('https://pc1.acme.hangar.dev.br');

    expect(resolveMobilePublicBaseUrl({
      baseUrl: 'https://base.example.com/',
      remote: { url: 'http://100.64.0.2:8765', id: 'pc' },
      connect: { url: 'https://user:pass@evil.example.com/', id: 'pc' },
    })).toBe('https://base.example.com');

    expect(resolveMobilePublicBaseUrl({
      baseUrl: 'http://192.168.1.5:8765',
      remote: { url: 'http://100.64.0.2:8765', id: 'pc' },
      connect: { url: 'http://pc1.local:8765', id: 'pc' },
    })).toBeUndefined();

    expect(resolveMobilePublicBaseUrl({
      baseUrl: 'https://user:pass@evil.example.com',
    })).toBeUndefined();
  });
});

describe('parseIntegrationApprovalEvent', () => {
  it('lê snapshot válido e descarta somente cartões malformados', () => {
    const valid = sampleCard();
    const raw = JSON.stringify({
      requests: [
        valid,
        { id: '', interaction_id: 'x' },
        { id: 'r2', interaction_id: 'i2', origin: 'pc::s', integration_id: 'g', integration_name: 'G', tool: 't', arguments_preview: '{}', reason: 'r', expires_at: Number.NaN },
      ],
    });
    expect(parseIntegrationApprovalEvent(raw)).toEqual({ requests: [valid] });
  });

  it('rejeita payloads de topo malformados retornando null', () => {
    expect(parseIntegrationApprovalEvent('{')).toBeNull();
    expect(parseIntegrationApprovalEvent('[]')).toBeNull();
    expect(parseIntegrationApprovalEvent('null')).toBeNull();
    expect(parseIntegrationApprovalEvent(JSON.stringify({ requests: 'nope' }))).toBeNull();
    expect(parseIntegrationApprovalEvent(JSON.stringify({}))).toBeNull();
  });
});

describe('integrationFailureText', () => {
  it('mapeia todos os códigos conhecidos e ignora desconhecidos e propriedades herdadas', () => {
    expect(integrationFailureText({ code: 'auth_required' })).toBe(m.integrations_err_auth_required());
    expect(integrationFailureText({ code: 'auth_expired' })).toBe(m.integrations_err_auth_expired());
    expect(integrationFailureText({ code: 'integration_owner_only' })).toBe(m.integrations_err_owner_only());
    expect(integrationFailureText({ code: 'integration_disabled' })).toBe(m.integrations_err_disabled());
    expect(integrationFailureText({ code: 'integration_already_exists' })).toBe(m.integrations_err_already_exists());
    expect(integrationFailureText({ code: 'integration_secrets_key_lost' })).toBe(m.integrations_err_keyring());
    expect(integrationFailureText({ code: 'integration_secrets_unavailable' })).toBe(m.integrations_err_keyring());
    expect(integrationFailureText({ code: 'approval_stale' })).toBe(m.integrations_err_stale());
    expect(integrationFailureText({ code: 'approval_answered' })).toBe(m.integrations_err_answered());
    expect(integrationFailureText({ code: 'approval_lost' })).toBe(m.integrations_approval_lost());
    expect(integrationFailureText({ code: 'approval_not_found' })).toBe(m.integrations_approval_lost());
    expect(integrationFailureText({ code: 'approval_conflict', message: '409: o cartão de aprovação foi atualizado; tente novamente' })).toBe(m.integrations_err_stale());
    expect(integrationFailureText({ code: 'approval_conflict', message: '409: este pedido de aprovação já foi respondido' })).toBe(m.integrations_err_answered());
    expect(integrationFailureText({ code: 'toString' })).toBeUndefined();
    expect(integrationFailureText({ code: 'unknown_code' })).toBeUndefined();
    expect(integrationFailureText(null)).toBeUndefined();
  });
});

describe('updateIntegration delta de allowed_tools', () => {
  it('envia add_allowed_tools e remove_allowed_tools mantendo allowed_tools opcional', async () => {
    const view = sampleView();
    const fetchMock = vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(new Response(JSON.stringify({ integration: { ...view, allowed_tools: ['create_issue'] } })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ integration: view })));

    await updateIntegration(server, 'github', { add_allowed_tools: ['create_issue'] });
    expect(JSON.parse(String(fetchMock.mock.calls[0][1]?.body))).toEqual({
      add_allowed_tools: ['create_issue'],
    });

    await updateIntegration(server, 'github', { remove_allowed_tools: ['create_issue'] });
    expect(JSON.parse(String(fetchMock.mock.calls[1][1]?.body))).toEqual({
      remove_allowed_tools: ['create_issue'],
    });
  });
});

describe('parsers e validadores compartilhados de integrações', () => {
  it('parseLines e parseScopes normalizam linhas e preservam vírgulas em escopos OAuth', () => {
    expect(parseLines('  proj-a \r\n\r\n  proj-b\n  ')).toEqual(['proj-a', 'proj-b']);
    expect(parseLines('  \n \r\n ')).toEqual([]);

    expect(parseScopes('openid  profile\temail\nread:user reports,read')).toEqual([
      'openid',
      'profile',
      'email',
      'read:user',
      'reports,read',
    ]);
    expect(parseScopes('  \t \n ')).toEqual([]);
  });

  it('isValidHeaderName segue tchar RFC 9110 e rejeita cabeçalhos reservados', () => {
    expect(isValidHeaderName('X-Api-Key')).toBe(true);
    expect(isValidHeaderName("x-custom_1!#$%&'*+-.^_`|~")).toBe(true);
    expect(isValidHeaderName('')).toBe(false);
    expect(isValidHeaderName('a'.repeat(257))).toBe(false);
    expect(isValidHeaderName('X(Key)')).toBe(false);
    expect(isValidHeaderName('X Key')).toBe(false);
    expect(isValidHeaderName('X:Key')).toBe(false);
    expect(isValidHeaderName('X-Café')).toBe(false);

    for (const reserved of RESERVED_HTTP_HEADERS) {
      expect(isValidHeaderName(reserved)).toBe(false);
    }
    expect(isValidHeaderName('Authorization')).toBe(false);
    expect(isValidHeaderName('Mcp-Session-Id')).toBe(false);
  });

  it('parseHeaders diferencia linha malformada, nome inválido/reservado e valor inválido', () => {
    expect(parseHeaders('')).toEqual({ ok: true, names: [], map: {} });
    expect(parseHeaders('  X-Api-Key: secret-1 \r\nX-Tenant:  acme\t1 \nX-Api-Key: secret-2')).toEqual({
      ok: true,
      names: ['x-api-key', 'x-tenant'],
      map: { 'x-api-key': 'secret-2', 'x-tenant': 'acme\t1' },
    });

    expect(parseHeaders('sem-separador')).toEqual({ ok: false, reason: 'invalid_line' });
    expect(parseHeaders(': valor')).toEqual({ ok: false, reason: 'invalid_line' });
    expect(parseHeaders('   : valor')).toEqual({ ok: false, reason: 'invalid_line' });
    expect(parseHeaders('X(Key): valor')).toEqual({ ok: false, reason: 'invalid_name', name: 'x(key)' });
    expect(parseHeaders('Authorization: Bearer x')).toEqual({ ok: false, reason: 'reserved_name', name: 'authorization' });
    expect(parseHeaders('Mcp-Protocol-Version: 2025-03-26')).toEqual({
      ok: false,
      reason: 'reserved_name',
      name: 'mcp-protocol-version',
    });
    expect(parseHeaders('X-Empty:   ')).toEqual({ ok: false, reason: 'invalid_value', name: 'x-empty' });
    expect(parseHeaders('X-Ctrl: ok\u0000bad')).toEqual({ ok: false, reason: 'invalid_value', name: 'x-ctrl' });

    const protoHeader = parseHeaders('__proto__: segredo\nX-Normal: ok');
    expect(protoHeader.ok).toBe(true);
    if (protoHeader.ok) {
      expect(Object.getPrototypeOf(protoHeader.map)).toBeNull();
      expect(protoHeader.names).toEqual(['__proto__', 'x-normal']);
      expect(JSON.stringify(protoHeader.map)).toBe('{"__proto__":"segredo","x-normal":"ok"}');
    }
  });

  it('parseEnvVars preserva espaços finais do valor e remove só \\r de CRLF', () => {
    expect(parseEnvVars('  \n\r\n')).toEqual({ ok: true, keys: [], map: {} });
    expect(parseEnvVars('LABEL=production \r\n  SPACED=  mid  \nEMPTY=\nEXPR=a=b=c')).toEqual({
      ok: true,
      keys: ['LABEL', 'SPACED', 'EMPTY', 'EXPR'],
      map: {
        LABEL: 'production ',
        SPACED: '  mid  ',
        EMPTY: '',
        EXPR: 'a=b=c',
      },
    });

    const protoEnv = parseEnvVars('__proto__=valor\nNORMAL=1');
    expect(protoEnv.ok).toBe(true);
    if (protoEnv.ok) {
      expect(Object.getPrototypeOf(protoEnv.map)).toBeNull();
      expect(protoEnv.keys).toEqual(['__proto__', 'NORMAL']);
      expect(JSON.stringify(protoEnv.map)).toBe('{"__proto__":"valor","NORMAL":"1"}');
    }

    expect(parseEnvVars('SEM_IGUAL')).toEqual({ ok: false, reason: 'invalid_line' });
    expect(parseEnvVars('=sem-chave')).toEqual({ ok: false, reason: 'invalid_line' });
    expect(parseEnvVars('  =sem-chave')).toEqual({ ok: false, reason: 'invalid_line' });
    expect(parseEnvVars('CHAVE INVALIDA=1')).toEqual({ ok: false, reason: 'invalid_key', key: 'CHAVE INVALIDA' });
    expect(parseEnvVars('BAD=val\u0000x')).toEqual({ ok: false, reason: 'invalid_value', key: 'BAD' });
  });

  it('formatCommandArgs e parseCommandArgs fazem ida e volta sem perda e rejeitam aspas abertas', () => {
    const roundTrips: string[][] = [
      [],
      ['npx', '-y', '@modelcontextprotocol/server-filesystem'],
      ['/opt/My Tools/server'],
      ['/opt/My Tools/server', '--label', 'hello world', 'a"b', "c'd"],
      ['C:\\Program Files\\tool\\mcp.exe', 'C:\\foo\\bar', 'end\\'],
      ['node', '-e', 'console.log("hi")'],
      ['cmd', ''],
      ['sh', '-c', 'line1\nline2'],
    ];
    for (const command of roundTrips) {
      const formatted = formatCommandArgs(command);
      expect(parseCommandArgs(formatted)).toEqual({ ok: true, args: command });
    }

    expect(parseCommandArgs('  ')).toEqual({ ok: true, args: [] });
    expect(parseCommandArgs(`--flag="my val" 'single arg' escaped\\ space`)).toEqual({
      ok: true,
      args: ['--flag=my val', 'single arg', 'escaped space'],
    });
    expect(parseCommandArgs('srv arg\\ ')).toEqual({ ok: true, args: ['srv', 'arg '] });
    expect(parseCommandArgs('srv arg   ')).toEqual({ ok: true, args: ['srv', 'arg'] });
    expect(parseCommandArgs('srv "arg "')).toEqual({ ok: true, args: ['srv', 'arg '] });
    expect(parseCommandArgs('npx -y server\n')).toEqual({ ok: true, args: ['npx', '-y', 'server'] });
    expect(parseCommandArgs('\n  npx -y server \n')).toEqual({ ok: true, args: ['npx', '-y', 'server'] });
    expect(parseCommandArgs('C:\\tools\\mcp.exe --port 3000')).toEqual({
      ok: true,
      args: ['C:\\tools\\mcp.exe', '--port', '3000'],
    });
    expect(parseCommandArgs('/opt/My Tools/server\r\n--dir\r\n/Users/me/My Docs')).toEqual({
      ok: true,
      args: ['/opt/My Tools/server', '--dir', '/Users/me/My Docs'],
    });
    expect(parseCommandArgs('npx "unclosed')).toEqual({ ok: false, unclosedQuote: '"' });
    expect(parseCommandArgs("npx 'unclosed")).toEqual({ ok: false, unclosedQuote: "'" });
    expect(parseCommandArgs('npx "escaped\\"')).toEqual({ ok: false, unclosedQuote: '"' });
    expect(parseCommandArgs('npx\n"unclosed')).toEqual({ ok: false, unclosedQuote: '"' });
  });

  it('isValidIntegrationUrl exige HTTPS ou loopback em HTTP quando há autenticação ou cabeçalhos', () => {
    expect(isValidIntegrationUrl('https://mcp.example.com/mcp', { hasAuthOrHeaders: true })).toEqual({ valid: true });
    expect(isValidIntegrationUrl('http://mcp.example.com/mcp', { hasAuthOrHeaders: false })).toEqual({ valid: true });

    for (const loopback of [
      'http://localhost/mcp',
      'http://localhost:8080/mcp',
      'http://127.0.0.1:3000/mcp',
      'http://[::1]:3000/mcp',
    ]) {
      expect(isValidIntegrationUrl(loopback, { hasAuthOrHeaders: true })).toEqual({ valid: true });
    }

    expect(isValidIntegrationUrl('http://mcp.example.com/mcp', { hasAuthOrHeaders: true })).toEqual({
      valid: false,
      insecure: true,
    });
    expect(isValidIntegrationUrl('http://192.168.1.50:8080/mcp', { hasAuthOrHeaders: true })).toEqual({
      valid: false,
      insecure: true,
    });

    expect(isValidIntegrationUrl('', { hasAuthOrHeaders: false })).toEqual({ valid: false });
    expect(isValidIntegrationUrl('ftp://mcp.example.com/mcp', { hasAuthOrHeaders: false })).toEqual({ valid: false });
    expect(isValidIntegrationUrl('https://user:pass@mcp.example.com/mcp', { hasAuthOrHeaders: false })).toEqual({
      valid: false,
    });
    expect(isValidIntegrationUrl('https://mcp.example.com/a b', { hasAuthOrHeaders: false })).toEqual({ valid: false });
    expect(isValidIntegrationUrl('https://mcp.example.com:0/mcp', { hasAuthOrHeaders: false })).toEqual({ valid: false });
  });
});

const found = (extra: Partial<AgentMcpServer> = {}): AgentMcpServer => ({
  name: 'rea',
  suggested_id: 'rea',
  transport: {
    kind: 'local_stdio',
    command: ['node', 'dist/server.js'],
    cwd: '/opt/rea',
    env: [
      { name: 'REA_TOKEN', value: '', to_enter: true },
      { name: 'HOME_DIR', value: '${HOME}', to_enter: false },
    ],
  },
  dropped: [],
  sources: [
    { agent: 'codex', account: 'default', file: '~/.codex/config.toml' },
    { agent: 'claude', account: 'default', file: '~/.claude.json' },
    { agent: 'claude', account: 'default', file: '~/.claude.json', project: '/w/site' },
    { agent: 'claude', account: 'jefferson', file: '~/.claude-jefferson/.claude.json' },
  ],
  ...extra,
});

const remote = (transport: Partial<Extract<NonNullable<AgentMcpServer['transport']>, { kind: 'remote_http' }>>) => found({
  name: 'github',
  suggested_id: 'github',
  transport: { kind: 'remote_http', url: 'https://api.example.com/mcp', headers: [], oauth: false, ...transport },
  sources: [{ agent: 'kimi', account: 'default', file: '~/.kimi-code/config.toml' }],
});

describe('MCPs achados nos agentes', () => {
  it('listAgentMcpServers lê a rota dos agentes e não quebra com listas ausentes', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(new Response(JSON.stringify({ servers: [found()], unreadable: [{ agent: 'pi', account: 'default', file: '~/.pi/agent/mcp.json', reason: 'invalid' }] })))
      .mockResolvedValueOnce(new Response(JSON.stringify({})));
    const scan = await listAgentMcpServers(server);
    expect(fetchMock.mock.calls[0][0]).toBe('https://a.test/api/integrations/catalog/agents');
    expect(fetchMock.mock.calls[0][1]?.method ?? 'GET').toBe('GET');
    expect(scan.servers).toEqual([found()]);
    expect(scan.unreadable).toHaveLength(1);
    await expect(listAgentMcpServers(server)).resolves.toEqual({ servers: [], unreadable: [] });
  });

  it('origem resumida lista os agentes na ordem do produto e conta arquivos distintos', () => {
    expect(agentMcpSourcesSummary(found())).toBe(`Claude, Codex · ${m.integrations_found_files({ n: 3 })}`);
    expect(agentMcpSourcesSummary({ sources: [{ agent: 'omp', account: 'default', file: '~/.omp/mcp.json' }] })).toBe('OMP');
  });

  it('local: comando, pasta e variáveis; a chave a digitar de novo chega vazia', () => {
    const draft = agentMcpEditorDraft(found({
      dropped: ['timeout', 'startup_timeout_sec'],
      transport: {
        kind: 'local_stdio',
        command: ['node', 'dist/server.js'],
        env: [{ name: 'REA_TOKEN', value: 'vazou', to_enter: true }, { name: 'HOME_DIR', value: '${HOME}', to_enter: false }],
      },
    }));
    expect(draft).toMatchObject({
      id: 'rea',
      name: 'rea',
      transport: 'local_stdio',
      command: ['node', 'dist/server.js'],
      cwd: '',
      auth: 'none',
      bearer: null,
      oauthAgain: false,
      values: [{ name: 'REA_TOKEN', value: '', to_enter: true }, { name: 'HOME_DIR', value: '${HOME}', to_enter: false }],
      from: m.integrations_found_from_note({ from: agentMcpSourcesSummary(found()) }),
      dropped: m.integrations_found_dropped({ settings: 'timeout, startup_timeout_sec' }),
    });
    expect(agentMcpEditorDraft(found())?.cwd).toBe('/opt/rea');
    expect(agentMcpEditorDraft(found())?.dropped).toBe('');
  });

  it('remota: token vence client ID, client ID vence OAuth automático, e sem nada fica sem autenticação', () => {
    const bearer = agentMcpEditorDraft(remote({
      bearer: { name: 'Authorization', value: '${GITHUB_TOKEN}', to_enter: false },
      oauth_client_id: 'cid',
      oauth: true,
      headers: [{ name: 'X-Team', value: 'core', to_enter: false }, { name: 'X-Key', value: '', to_enter: true }],
    }));
    expect(bearer).toMatchObject({
      transport: 'remote_http',
      url: 'https://api.example.com/mcp',
      auth: 'bearer',
      bearer: { value: '${GITHUB_TOKEN}', to_enter: false },
      oauthAgain: false,
      values: [{ name: 'X-Team', value: 'core', to_enter: false }, { name: 'X-Key', value: '', to_enter: true }],
    });
    expect(agentMcpEditorDraft(remote({ bearer: { name: 'Authorization', value: '', to_enter: true } }))?.bearer)
      .toEqual({ name: 'Authorization', value: '', to_enter: true });
    expect(agentMcpEditorDraft(remote({ oauth_client_id: 'cid', oauth: true }))).toMatchObject({ auth: 'oauth_manual_client', clientId: 'cid', oauthAgain: false });
    expect(agentMcpEditorDraft(remote({ oauth: true }))).toMatchObject({ auth: 'oauth_dcr', clientId: '', oauthAgain: true });
    expect(agentMcpEditorDraft(remote({}))).toMatchObject({ auth: 'none', oauthAgain: false });
  });

  it('não suportado ou já adicionado não vai ao formulário', () => {
    const sse = found({ transport: undefined, unsupported: 'sse' });
    expect(agentMcpEditorDraft(sse)).toBeNull();
    expect(canAddAgentMcpServer(sse)).toBe(false);
    expect(canAddAgentMcpServer(found({ added_as: 'rea' }))).toBe(false);
    expect(canAddAgentMcpServer(found())).toBe(true);
  });

  it('releitura igual devolve o mesmo objeto; só o servidor que mudou é trocado', () => {
    const a = found();
    const b = remote({});
    const prev = { servers: [a, b], unreadable: [] };
    expect(keepSameAgentMcpScan(prev, { servers: [found(), remote({})], unreadable: [] })).toBe(prev);
    const next = keepSameAgentMcpScan(prev, { servers: [found(), { ...remote({}), added_as: 'github' }], unreadable: [] });
    expect(next).not.toBe(prev);
    expect(next.servers[0]).toBe(a);
    expect(next.servers[1]).not.toBe(b);
    expect(next.unreadable).toBe(prev.unreadable);
    expect(keepSameAgentMcpScan(null, prev)).toBe(prev);
  });
});

describe('integração pelo app do Hangar', () => {
  it('Slack pelo app do Hangar é criado com transporte nativo e login sem segredo', () => {
    expect(hangarAppIntegrationInput({
      id: 'slack-app', name: 'Slack', auth_kind: 'oauth_hangar_app', url: 'https://slack.com', hangar_app: { service: 'slack' },
    }, 'slack-app-2')).toEqual({
      id: 'slack-app-2',
      name: 'Slack',
      preset: 'slack-app',
      transport: { kind: 'builtin', service: 'slack' },
      auth: { kind: 'oauth_hangar_app' },
    });
  });

  it('Google pelo app do Hangar (sem hangar_app no catálogo) é criado no MCP remoto do preset', () => {
    const url = 'https://gmailmcp.googleapis.com/mcp/v1self';
    expect(hangarAppIntegrationInput({ id: 'google-gmail-app', name: 'Gmail', auth_kind: 'oauth_hangar_app', url }, 'google-gmail-app')).toEqual({
      id: 'google-gmail-app',
      name: 'Gmail',
      preset: 'google-gmail-app',
      transport: { kind: 'remote_http', url },
      auth: { kind: 'oauth_hangar_app' },
    });
  });

  it('preset que não é do app do Hangar não vira criação de um clique', () => {
    expect(hangarAppIntegrationInput({ id: 'google-gmail', name: 'Gmail', auth_kind: 'oauth_manual_client', url: 'https://x' }, 'google-gmail')).toBeNull();
  });

  it('app do Hangar sem hangar_app fora do Google fica sem criar (servidor mais novo)', () => {
    expect(hangarAppIntegrationInput({ id: 'slack-app', name: 'Slack', auth_kind: 'oauth_hangar_app', url: 'https://slack.com' }, 'slack-app')).toBeNull();
  });

  it('Google pelo projeto próprio leva o Client ID digitado ou as credenciais de outra integração', () => {
    const own = { id: 'google-gmail', name: 'Gmail (projeto próprio)', url: 'https://gmailmcp.googleapis.com/mcp/v1self', default_scopes: ['a', 'b'] };
    const base = {
      id: 'google-gmail-2',
      name: 'Gmail (projeto próprio)',
      preset: 'google-gmail',
      transport: { kind: 'remote_http', url: own.url, header_names: [] },
      policy: 'read_free_ask_write',
      pinned: false,
      projects: [],
    };
    expect(presetIntegrationInput(own, 'google-gmail-2', { clientId: ' 123.apps ', clientSecret: ' GOCSPX ' })).toEqual({
      ...base,
      auth: { kind: 'oauth_manual_client', client_id: '123.apps', scopes: ['a', 'b'] },
      secrets: { oauth_client_secret: 'GOCSPX' },
    });
    expect(presetIntegrationInput(own, 'google-gmail-2', { clientId: '123.apps', clientSecret: '  ' })).not.toHaveProperty('secrets');
    expect(presetIntegrationInput(own, 'google-gmail-2', { reuseFrom: 'google-drive' })).toEqual({
      ...base,
      auth: { kind: 'oauth_manual_client', client_id: '', scopes: ['a', 'b'] },
      reuse_google_credentials_from: 'google-drive',
    });
  });

  it('Google pelo app do Hangar só quando o login é o do app', () => {
    expect(isGoogleHangarApp('google-gmail-app', 'oauth_hangar_app')).toBe(true);
    expect(isGoogleHangarApp('google-gmail', 'oauth_manual_client')).toBe(false);
    expect(isGoogleHangarApp('slack-app', 'oauth_hangar_app')).toBe(false);
  });

  it('só OAuth de MCP remoto e o app do Hangar abrem login', () => {
    const view = (transport: string, auth: string) =>
      ({ transport: { kind: transport }, auth: { kind: auth } }) as unknown as IntegrationView;
    expect(supportsIntegrationOAuth(view('builtin', 'oauth_hangar_app'))).toBe(true);
    expect(supportsIntegrationOAuth(view('remote_http', 'oauth_hangar_app'))).toBe(true);
    expect(supportsIntegrationOAuth(view('remote_http', 'oauth_dcr'))).toBe(true);
    expect(supportsIntegrationOAuth(view('remote_http', 'oauth_manual_client'))).toBe(true);
    expect(supportsIntegrationOAuth(view('remote_http', 'bearer'))).toBe(false);
    expect(supportsIntegrationOAuth(view('local_stdio', 'none'))).toBe(false);
    expect(supportsIntegrationOAuth(view('websocket', 'oauth_dcr'))).toBe(false);
  });

  it('transporte ou login de tipo que este app não conhece marcam a integração como desconhecida', () => {
    const slack = { ...sampleView(), transport: { kind: 'builtin', service: 'slack' }, auth: { kind: 'oauth_hangar_app' } } as IntegrationView;
    expect(isUnknownIntegration(slack)).toBe(false);
    expect(isUnknownIntegration(sampleView())).toBe(false);
    expect(isUnknownIntegration({ ...slack, transport: { kind: 'websocket' } } as unknown as IntegrationView)).toBe(true);
    expect(isUnknownIntegration({ ...slack, auth: { kind: 'passkey' } } as unknown as IntegrationView)).toBe(true);
  });

  it('entrada que o servidor não leu não pede para atualizar o app', () => {
    const unread = { transport: { kind: 'unreadable' }, auth: { kind: 'none' } } as unknown as IntegrationView;
    const future = { transport: { kind: 'websocket' }, auth: { kind: 'none' } } as unknown as IntegrationView;
    expect([unread, future, sampleView()].map(isUnreadableIntegration)).toEqual([true, false, false]);
    expect(unknownIntegrationText(sampleView())).toBeNull();
    expect(unknownIntegrationText(unread)).toBeTruthy();
    expect(unknownIntegrationText(unread)).not.toBe(unknownIntegrationText(future));
    expect(supportsIntegrationOAuth(unread)).toBe(false);
  });

  it('testIntegration repassa o rótulo da conta que o teste leu', async () => {
    vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(new Response(JSON.stringify({ status: 'ready', tools: [], account_label: 'Hangar Teste · contato' })));
    await expect(testIntegration(server, 'slack-app')).resolves.toEqual({
      status: 'ready',
      tools: [],
      account_label: 'Hangar Teste · contato',
    });  });
});


const view = (id: string, extra: Partial<IntegrationView> = {}): IntegrationView => ({
  id, name: id, preset: id, enabled: true, transport: { kind: 'builtin', service: id }, auth: { kind: 'oauth_hangar_app' },
  policy: 'read_free_ask_write', pinned: false, projects: [], allowed_tools: [], created_at: 1, updated_at: 1, status: 'ready', ...extra,
});
const preset = (id: string, category: string, extra: Partial<IntegrationPreset> = {}): IntegrationPreset => ({
  id, name: id, category, description: `about ${id}`, url: 'https://x.test/mcp', url_editable: false, auth_kind: 'oauth_dcr',
  default_scopes: [], requires_loopback_redirect: false, ...extra,
});

describe('página de integrações', () => {
  it('agrupa Google primeiro, depois as categorias, e deixa sem título o que não tem rótulo', () => {
    const presets = [
      preset('slack-app', 'productivity'), preset('linear', 'dev'), preset('odd', 'future'),
      preset('google-gmail-app', 'productivity', { group: 'google' }), preset('google-drive', 'productivity', { group: 'google' }),
    ];
    const groups = groupIntegrations([
      view('linear'), view('google-gmail-app'), view('custom', { preset: null }), view('slack-app'), view('odd'), view('google-drive'),
    ], presets);
    expect(groups.map((g) => [g.key, g.items.map((i) => i.id)])).toEqual([
      ['google', ['google-gmail-app', 'google-drive']],
      ['productivity', ['slack-app']],
      ['dev', ['linear']],
      [null, ['custom', 'odd']],
    ]);
    expect(groups[0].label).toBe(m.integrations_google_title());
    expect(groups[1].label).toBe(m.integrations_category_productivity());
    expect(groups[3].label).toBeNull();
  });

  it('grupo do preset vem do servidor e, sem ele, reconhece os seis do Google pelo id', () => {
    expect(presetGroup({ id: 'google-gmail', group: 'outro' })).toBe('outro');
    for (const id of ['google-gmail', 'google-drive', 'google-calendar', 'google-gmail-app', 'google-drive-app', 'google-calendar-app']) {
      expect(presetGroup({ id })).toBe('google');
    }
    expect(presetGroup({ id: 'google-photos' })).toBeNull();
    expect(presetGroup({ id: 'notion', group: null })).toBeNull();
  });

  it('pede atenção no login vencido e no login pendente com falha registrada, não no erro de conexão', () => {
    expect(integrationNeedsAttention(view('a', { status: 'auth_expired' }))).toBe(true);
    expect(integrationNeedsAttention(view('a', { status: 'error' }))).toBe(false);
    expect(integrationNeedsAttention(view('a', { status: 'error', last_error: 'connection refused' }))).toBe(false);
    expect(integrationNeedsAttention(view('a', { status: 'auth_required' }))).toBe(false);
    expect(integrationNeedsAttention(view('a', { status: 'auth_required', last_error: 'oauth discovery' }))).toBe(true);
    expect(integrationNeedsAttention(view('a', { status: 'disabled', last_error: 'x' }))).toBe(false);
  });

  it('grade do catálogo tira o Google e os escondidos e filtra por busca e categoria', () => {
    const presets = [
      preset('google-gmail-app', 'productivity', { group: 'google' }), preset('google-gmail', 'productivity', { group: 'google' }),
      preset('slack', 'productivity', { hidden: true }),
      preset('notion', 'productivity'), preset('linear', 'dev'), preset('figma', 'design'),
    ];
    expect(catalogGridPresets(presets).map((p) => p.id)).toEqual(['notion', 'linear', 'figma']);
    expect(catalogGridPresets(presets, { category: 'dev' }).map((p) => p.id)).toEqual(['linear']);
    expect(catalogGridPresets(presets, { query: ' NOTI ' }).map((p) => p.id)).toEqual(['notion']);
    expect(catalogCategories(presets)).toEqual(['productivity', 'dev', 'design']);
  });

  it('cartão do Google usa os de um clique e, sem eles, os de projeto próprio, na ordem do catálogo', () => {
    const own = ['google-gmail', 'google-drive', 'google-calendar'].map((id) => preset(id, 'productivity', { group: 'google', auth_kind: 'oauth_manual_client' }));
    const app = ['google-gmail-app', 'google-drive-app'].map((id) => preset(id, 'productivity', { group: 'google', auth_kind: 'oauth_hangar_app' }));
    const hidden = preset('google-calendar-app', 'productivity', { group: 'google', auth_kind: 'oauth_hangar_app', hidden: true });
    expect(googleCardPresets([...own, ...app, hidden])).toMatchObject({ mode: 'app', presets: [{ id: 'google-gmail-app' }, { id: 'google-drive-app' }] });
    expect(googleCardPresets(own)).toMatchObject({ mode: 'own', presets: [{ id: 'google-gmail' }, { id: 'google-drive' }, { id: 'google-calendar' }] });
    // Servidor antigo sem `group`: o id reconhece os do Google.
    expect(googleCardPresets([preset('google-gmail-app', 'productivity', { auth_kind: 'oauth_hangar_app' })]))
      .toMatchObject({ mode: 'app', presets: [{ id: 'google-gmail-app' }] });
    expect(googleCardPresets([preset('notion', 'productivity')])).toBeNull();
  });

  it('serviço conectado vence o login pendente, que vence o desligado', () => {
    expect(presetConnection('gmail', [view('x', { preset: 'gmail', status: 'disabled' })]).kind).toBe('off');
    expect(presetConnection('gmail', [view('x', { preset: 'gmail', status: 'disabled' }), view('y', { preset: 'gmail', status: 'auth_required' })]))
      .toMatchObject({ kind: 'needs_login', integration: { id: 'y' } });
    expect(presetConnection('gmail', [view('y', { preset: 'gmail', status: 'auth_expired' }), view('z', { preset: 'gmail' })]))
      .toMatchObject({ kind: 'connected', integration: { id: 'z' } });
    expect(presetConnection('gmail', []).kind).toBe('none');
    expect(presetConnection('gmail', [view('y', { preset: 'gmail', status: 'auth_expired' }), view('e', { preset: 'gmail', status: 'error' })]))
      .toMatchObject({ kind: 'broken', integration: { id: 'e' } });
    expect(presetConnection('gmail', [view('f', { preset: 'gmail', status: 'auth_required', last_error: 'oauth discovery' })]).kind).toBe('broken');
    expect(presetConnection('gmail', [view('e', { preset: 'gmail', status: 'error' }), view('z', { preset: 'gmail' })]).kind).toBe('connected');
    expect(suggestIntegrationId('gmail', ['gmail', 'gmail-2'])).toBe('gmail-3');
  });

  it('tira o id e a miniatura só de link de vídeo do YouTube', () => {
    expect(youtubeVideoId('https://youtu.be/SbOWaGgGjTw')).toBe('SbOWaGgGjTw');
    expect(youtubeVideoId('https://www.youtube.com/watch?v=SbOWaGgGjTw&t=3')).toBe('SbOWaGgGjTw');
    expect(youtubeVideoId('https://youtube.com/shorts/SbOWaGgGjTw')).toBe('SbOWaGgGjTw');
    expect(youtubeVideoId('http://youtu.be/SbOWaGgGjTw')).toBeNull();
    expect(youtubeVideoId('https://hangar.dev.br/video.mp4')).toBeNull();
    expect(youtubeVideoId('https://youtu.be/curto')).toBeNull();
    expect(youtubeThumbnailUrl('https://youtu.be/SbOWaGgGjTw')).toBe('https://i.ytimg.com/vi/SbOWaGgGjTw/hqdefault.jpg');
  });
});

describe('integrações entre máquinas', () => {
  const machine = (extra: Partial<RemoteMachine> = {}): RemoteMachine => ({
    server_id: 'srv-nb',
    name: 'notebook',
    online: true,
    last_seen: null,
    outdated: false,
    integrations: [],
    ...extra,
  });
  const remote = (extra: Partial<RemoteIntegration> = {}): RemoteIntegration => ({
    id: 'gmail',
    name: 'Gmail',
    status: 'ready',
    policy: 'read_free_ask_write',
    hidden_here: false,
    ...extra,
  });

  it('clientes de C7, C3b, C4 e copiar daqui usam as rotas e corpos do contrato', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(new Response(JSON.stringify([machine({ integrations: [remote()] })])))
      .mockResolvedValueOnce(new Response(JSON.stringify({ remote_hidden: ['gmail@srv-nb'] })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ results: [{ server_id: 'srv-nb', status: 'queued' }] })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ server_id: 'srv-me', status: 'copied' })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ unexpected: true })));

    await expect(listRemoteIntegrations(server)).resolves.toEqual([machine({ integrations: [remote()] })]);
    expect(fetchMock.mock.calls[0][0]).toBe('https://a.test/api/integrations/remote');

    await expect(setRemoteHidden(server, 'gmail@srv-nb', true)).resolves.toEqual(['gmail@srv-nb']);
    expect(fetchMock.mock.calls[1][0]).toBe('https://a.test/api/integrations/remote/hidden');
    expect(fetchMock.mock.calls[1][1]?.method).toBe('PUT');
    expect(JSON.parse(String(fetchMock.mock.calls[1][1]?.body))).toEqual({ key: 'gmail@srv-nb', hidden: true });

    await expect(copyIntegration(server, 'a/b', ['srv-nb'])).resolves.toEqual([{ server_id: 'srv-nb', status: 'queued' }]);
    expect(fetchMock.mock.calls[2][0]).toBe('https://a.test/api/integrations/a%2Fb/copy');
    expect(fetchMock.mock.calls[2][1]?.method).toBe('POST');
    expect(JSON.parse(String(fetchMock.mock.calls[2][1]?.body))).toEqual({ to: ['srv-nb'] });

    await expect(copyIntegrationHere(server, 'srv-nb', 'gmail')).resolves.toEqual([{ server_id: 'srv-me', status: 'copied' }]);
    expect(fetchMock.mock.calls[3][0]).toBe('https://a.test/api/integrations/remote/copy-here');
    expect(JSON.parse(String(fetchMock.mock.calls[3][1]?.body))).toEqual({ server_id: 'srv-nb', id: 'gmail' });

    // Servidor sem a rota nova responde outra forma: a lista fica vazia, sem quebrar a tela.
    await expect(listRemoteIntegrations(server)).resolves.toEqual([]);
  });

  it.each([404, 405])('servidor antigo responde %i à lista das outras máquinas: lista vazia', async (status) => {
    const detail = { detail: { code: 'method_not_allowed', params: {}, msg: 'método não aceito nesta rota' } };
    vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(new Response(JSON.stringify(detail), { status }));
    await expect(listRemoteIntegrations(server)).resolves.toEqual([]);
  });

  it('erros das máquinas viram frase', () => {
    expect(integrationFailureText({ code: 'integration_owner_offline' })).toBe(m.integrations_err_owner_offline());
    expect(integrationFailureText({ code: 'integration_owner_outdated' })).toBe(m.integrations_err_owner_outdated());
    expect(integrationFailureText({ code: 'integration_machine_unknown' })).toBe(m.integrations_err_machine_unknown());
  });

  it('repasse: desligar uma de "todas" vira "só" as outras; religar a última volta a "todas"; esvaziar vira "nenhuma"', () => {
    const known = ['a', 'b', 'c'];
    expect(shareIncludes(undefined, 'a')).toBe(true);
    expect(shareIncludes({ mode: 'none', machines: ['a'] }, 'a')).toBe(false);
    expect(shareIncludes({ mode: 'only', machines: ['a'] }, 'a')).toBe(true);
    expect(toggleShare(undefined, 'b', false, known)).toEqual({ mode: 'only', machines: ['a', 'c'] });
    expect(toggleShare({ mode: 'only', machines: ['a', 'c'] }, 'b', true, known)).toEqual({ mode: 'all', machines: [] });
    expect(toggleShare({ mode: 'only', machines: ['a'] }, 'a', false, known)).toEqual({ mode: 'none', machines: [] });
    expect(toggleShare({ mode: 'none', machines: [] }, 'c', true, known)).toEqual({ mode: 'only', machines: ['c'] });
    // Máquina que saiu da frota continua na lista: só a escolhida muda.
    expect(toggleShare({ mode: 'only', machines: ['velha', 'a'] }, 'b', true, known)).toEqual({ mode: 'only', machines: ['velha', 'a', 'b'] });
  });

  it('só local: comando nesta máquina ou endereço de loopback', () => {
    const local = (transport: IntegrationView['transport']) => integrationIsLocalOnly({ ...sampleView(), transport });
    expect(local({ kind: 'local_stdio', command: ['npx', 'x'], env_keys: [] })).toBe(true);
    expect(local({ kind: 'remote_http', url: 'http://localhost:3000/mcp', header_names: [] })).toBe(true);
    expect(local({ kind: 'remote_http', url: 'http://api.localhost/mcp', header_names: [] })).toBe(true);
    expect(local({ kind: 'remote_http', url: 'http://127.0.0.2:9/mcp', header_names: [] })).toBe(true);
    expect(local({ kind: 'remote_http', url: 'http://[::1]:9/mcp', header_names: [] })).toBe(true);
    expect(local({ kind: 'remote_http', url: 'http://0.0.0.0/mcp', header_names: [] })).toBe(true);
    expect(local({ kind: 'remote_http', url: 'http://localhost./mcp', header_names: [] })).toBe(true);
    expect(local({ kind: 'remote_http', url: 'http://[::ffff:127.0.0.1]/mcp', header_names: [] })).toBe(true);
    expect(local({ kind: 'remote_http', url: 'http://[::ffff:192.168.0.1]/mcp', header_names: [] })).toBe(false);
    expect(local({ kind: 'remote_http', url: 'https://mcp.notion.com/mcp', header_names: [] })).toBe(false);
    expect(local({ kind: 'builtin', service: 'slack' })).toBe(false);
  });

  it('estado da máquina: online, antiga, desligada com e sem visto por último', () => {
    vi.spyOn(Date, 'now').mockReturnValue(Date.parse('2026-12-17T12:00:00Z'));
    expect(remoteMachineStatusText(machine())).toBe(m.integrations_remote_online());
    expect(remoteMachineStatusText(machine({ outdated: true }))).toBe(m.integrations_remote_outdated());
    expect(remoteMachineStatusText(machine({ online: false }))).toBe(m.integrations_remote_offline());
    expect(remoteMachineStatusText(machine({ online: false, last_seen: '2026-12-17T10:00:00Z' })))
      .toBe(m.integrations_remote_offline_seen({ ago: m.tempo_h_atras({ n: 2 }) }));
  });

  it('pílula da integração remota: escondida, fora do ar e o estado na dona', () => {
    expect(remoteIntegrationPill(machine(), remote())).toEqual({ text: m.integrations_remote_available(), tone: 'ok' });
    expect(remoteIntegrationPill(machine(), remote({ hidden_here: true })).text).toBe(m.integrations_remote_hidden());
    expect(remoteIntegrationPill(machine({ online: false }), remote()).text).toBe(m.integrations_remote_offline_pill());
    expect(remoteIntegrationPill(machine(), remote({ status: 'auth_expired' })))
      .toEqual({ text: m.integrations_remote_needs_login({ machine: 'notebook' }), tone: 'warning' });
    expect(remoteIntegrationPill(machine(), remote({ status: 'disabled' })).text).toBe(m.integrations_remote_disabled({ machine: 'notebook' }));
    expect(remoteIntegrationPill(machine(), remote({ status: 'error' })))
      .toEqual({ text: m.integrations_remote_error({ machine: 'notebook' }), tone: 'danger' });
  });

  it('resultado e registro da cópia por máquina', () => {
    expect(copyResultText({ server_id: 'x', status: 'copied' }, 'pc', 'gmail')).toBe(m.integrations_copy_result_copied({ machine: 'pc' }));
    expect(copyResultText({ server_id: 'x', status: 'conflict' }, 'pc', 'gmail'))
      .toBe(m.integrations_copy_result_conflict({ machine: 'pc', id: 'gmail' }));
    expect(copyResultText({ server_id: 'x', status: 'failed', message: 'rede' }, 'pc', 'gmail'))
      .toBe(m.integrations_copy_result_failed({ machine: 'pc', message: 'rede' }));
    expect(copyResultOk({ server_id: 'x', status: 'queued' })).toBe(true);
    expect(copyResultOk({ server_id: 'x', status: 'old_version' })).toBe(false);
    expect(copyRecordText({ server_id: 'x', status: 'copied', at: 'z' }, 'pc', 'gmail')).toBeNull();
    expect(copyRecordText({ server_id: 'x', status: 'queued', at: 'z' }, 'pc', 'gmail')).toBe(m.integrations_copies_queued({ machine: 'pc' }));
    expect(copyRecordText({ server_id: 'x', status: 'failed', message: 'rede', at: 'z' }, 'pc', 'gmail'))
      .toBe(m.integrations_copies_failed({ machine: 'pc', message: 'rede' }));
    expect(copyRecordText({ server_id: 'x', status: 'preset_unavailable', at: 'z' }, 'pc', 'gmail'))
      .toBe(m.integrations_copy_result_preset_unavailable({ machine: 'pc' }));
  });

  it('a cópia existe quando a máquina está entre os membros do login ou a última cópia para ela deu certo', () => {
    expect(hasLoginCopy({ ...sampleView(), login_members: ['me', 'srv-nb'] }, 'srv-nb')).toBe(true);
    expect(hasLoginCopy({ ...sampleView(), copies: [{ server_id: 'srv-nb', status: 'copied', at: '2026-12-17T18:00:00Z' }] }, 'srv-nb')).toBe(true);
    expect(hasLoginCopy({ ...sampleView(), copies: [{ server_id: 'srv-nb', status: 'queued', at: '2026-12-17T18:00:00Z' }] }, 'srv-nb')).toBe(false);
    expect(hasLoginCopy(sampleView(), 'srv-nb')).toBe(false);
  });

  it('só o Slack troca o acesso a cada renovação', () => {
    expect(integrationRotatesToken({ ...sampleView(), transport: { kind: 'builtin', service: 'slack' } })).toBe(true);
    expect(integrationRotatesToken(sampleView())).toBe(false);
  });
});
