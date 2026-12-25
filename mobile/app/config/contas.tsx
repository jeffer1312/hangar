import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Alert, Linking, ScrollView, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { ACCOUNT_FILTERS, accountInFilter, accountMatches, codexCliAusente, credentialAuth, credentialGroup, deleteCodexAccountForServer,
  getCodexAccountsForServer, getCredentialsForServer, accountDeletedNotice, motivoLoginIndisponivel, parseAccountSort, sortAccounts,
  getOpenCodeProviders, disconnectOpenCode, getAntigravityAccountsForServer, deleteAntigravityAccountForServer, signOutAntigravityAccountForServer, providerName, createSessionForServer, orderedAccounts, withAccountOrder,
  type AccountFilter, type AccountOrderProvider, type AccountSort, type AntigravityAccount, type AntigravityAccounts, type CodexAccount, type Credencial, type OpenCodeProvider, type Server } from '@hangar/core';
import { Pagina } from '../../src/features/config/Pagina';
import { PageHeader, Pill, type PageAction } from '../../src/features/config/PageHeader';
import { SectionCard } from '../../src/features/config/SectionCard';
import { InfoNotice } from '../../src/features/config/InfoNotice';
import { CodexContaLogin, forgetCodexLogin } from '../../src/features/config/CodexContaLogin';
import { keptGet, serverScope, useKept, useKeptPage } from '../../src/features/config/keptState';
import { AntigravityContaLogin, abandonAntigravityLogin } from '../../src/features/config/AntigravityContaLogin';
import { AntigravityTermos } from '../../src/features/config/AntigravityTermos';
import { antigravityAccountLabel, antigravityLoginText } from '../../src/features/accounts/antigravity';
import { OpenCodeProviderSheet, openCodeGlyph, openCodeVia, type OpenCodeTarget } from '../../src/features/accounts/OpenCodeProviders';
import { ResetFeedback } from '../../src/features/accounts/CodexReset';
import { EngineStatus, useEngines } from '../../src/features/accounts/Engines';
import { ProxyCard, managedVersion, useProxyUpdate } from '../../src/features/accounts/ProxyUpdate';
import { ClaudeAccountCreate } from '../../src/features/accounts/ClaudeAccountCreate';
import { accountOrderProvider, accountPlace, useSaveAccountOrder } from '../../src/features/accounts/AccountOrder';
import { AccountRow, type AccountRowData, type AccountRowHandlers } from '../../src/features/accounts/AccountRow';
import { AccountSearch, FilterChips, SortControl, type SortOption } from '../../src/features/accounts/AccountsToolbar';
import { useServers } from '../../src/stores/servers';
import { prefs } from '../../src/stores/prefs';
import * as m from '@hangar/core/src/paraglide/messages';

type CredentialGroup = ReturnType<typeof credentialGroup>;
type Subject = Pick<Credencial, 'tipo' | 'nome' | 'nome_natural' | 'login' | 'cota' | 'ativa'>;
type IdentityRow = AccountRowData & { group: CredentialGroup; subject: Subject };
const EngineEditor = lazy(() => import('../../src/features/accounts/EngineEditor').then(module => ({ default: module.EngineEditor })));
const CliproxyWizard = lazy(() => import('../../src/features/accounts/CliproxyWizard').then(module => ({ default: module.CliproxyWizard })));
const capitalize = (plan: string | null | undefined) => plan ? `${plan.charAt(0).toUpperCase()}${plan.slice(1)}` : '';
const SORT_KEY = 'accounts_sort';
// A ordem dos grupos de antes vira a ordem recebida da lista única.
const GROUP_ORDER: CredentialGroup[] = ['subscription', 'claude_engine', 'api_key', 'unknown'];
const windowLabel = (label: string) => label === '5h' ? m.rate_5h() : label === '7d' ? m.accounts_window_week() : label;
const windowRank = (label: string) => label === '5h' ? 0 : label === '7d' ? 1 : 2;
const readSort = (): AccountSort => {
  try { return parseAccountSort(prefs.getString(SORT_KEY)); } catch { return null; }
};
const providerOf = (credential: Credencial | null, account: CodexAccount | null): AccountRowData['provider'] => {
  if (credential?.tipo === 'claude') return 'claude';
  if (credential?.tipo === 'codex' || account) return 'codex';
  if (credential?.tipo === 'antigravity') return 'antigravity';
  if (credential && (credential.id.startsWith('kimi:') || credential.base_url?.includes('kimi'))) return 'kimi';
  return '';
};

export default function Contas() {
  const server = useServers((state) => state.active());
  return <ServerAccounts key={JSON.stringify([server?.id, server?.baseUrl, server?.token])} server={server} />;
}

const NONE: ReadonlySet<string> = new Set();

function ServerAccounts({ server }: { server: Server | null }) {
  // O login aberto (Codex, Antigravity), as remoções em curso e o erro delas ficam com o servidor: sair e voltar
  // mostra a folha e o resultado.
  const k = useKeptPage('accounts', server ? serverScope(server) : '');
  const [accounts, setAccounts] = useState<CodexAccount[]>([]);
  const [credentials, setCredentials] = useState<Credencial[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  // Falha de apagar ou sair de uma conta: fica até a próxima ação, mesmo chegando com a tela fechada.
  const [actionError, setActionError] = useKept(k('actionError'), '');
  const [loginAccount, setLoginAccount] = useKept<string | null>(k('loginAccount'), null);
  const [newLogin, setNewLogin] = useKept(k('newLogin'), false);
  const [newClaude, setNewClaude] = useState(false);
  const [cliproxyWizard, setCliproxyWizard] = useState(false);
  // Contas Google do Antigravity: lista própria, mais lenta (o servidor roda o `agy models` de cada uma).
  const [agy, setAgy] = useState<AntigravityAccounts | null>(null);
  const [agyError, setAgyError] = useState('');
  const [agyLogin, setAgyLogin] = useKept<{ accountId?: string } | null>(k('agyLogin'), null);
  // Conta padrão com o painel dos Termos aberto; o login concluído dela pede os Termos na próxima lista.
  const [agyTerms, setAgyTerms] = useState<AntigravityAccount | null>(null);
  const termsAfterLogin = useRef(false);
  const agyGeneration = useRef(0);
  // Provedores ligados no OpenCode; `null` = servidor sem a rota ou convidado, e a tela segue sem eles.
  const [openCode, setOpenCode] = useState<OpenCodeProvider[] | null>(null);
  const [openCodeError, setOpenCodeError] = useState('');
  const [openCodeTarget, setOpenCodeTarget] = useState<OpenCodeTarget | null>(null);
  const openCodeGeneration = useRef(0);
  const [deleting, setDeleting] = useKept<ReadonlySet<string>>(k('deleting'), NONE);
  // Leitura síncrona: dois alertas abertos antes do primeiro sim ainda veem o `deleting` do render.
  const deletingNow = (id: string) => keptGet(k('deleting'), NONE).has(id);
  const generation = useRef(0);
  const controller = useRef<AbortController | null>(null);
  const alive = useRef(true);
  const [filter, setFilter] = useState<AccountFilter>('all');
  const [term, setTerm] = useState('');
  const [sort, setSortState] = useState<AccountSort>(readSort);
  const setSort = useCallback((next: AccountSort) => {
    setSortState(next);
    try { if (next) prefs.set(SORT_KEY, JSON.stringify(next)); else prefs.remove(SORT_KEY); } catch { /* preferência local: falhar só não lembra a ordem */ }
  }, []);
  const rowCache = useRef(new Map<string, { sig: string; row: IdentityRow }>());
  const painted = useRef(false);
  const handlersNow = useRef<AccountRowHandlers | null>(null);
  const router = useRouter();
  // Mesmo objeto em toda pintura: as linhas memorizadas não redesenham por causa dele.
  const handlers = useMemo<AccountRowHandlers>(() => ({
    signIn: (id) => handlersNow.current?.signIn(id),
    remove: (account) => handlersNow.current?.remove(account),
    editEngine: (name) => handlersNow.current?.editEngine(name),
    removeEngine: (name) => handlersNow.current?.removeEngine(name),
    refreshClaude: () => handlersNow.current?.refreshClaude() ?? Promise.resolve(),
    antigravitySignIn: (id) => handlersNow.current?.antigravitySignIn(id),
    antigravitySignOut: (account) => handlersNow.current?.antigravitySignOut(account),
    antigravityRemove: (account) => handlersNow.current?.antigravityRemove(account),
    antigravityTerms: (account) => handlersNow.current?.antigravityTerms(account),
    openCodeOpen: (provider, connection) => handlersNow.current?.openCodeOpen(provider, connection),
    openCodeSignIn: (provider, connection) => handlersNow.current?.openCodeSignIn(provider, connection),
    openCodeDisconnect: (name, connection) => handlersNow.current?.openCodeDisconnect(name, connection),
    saveOrder: (provider, order) => handlersNow.current?.saveOrder(provider, order),
  }), []);
  // Gravadas com uma leitura a caminho: ela pode trazer a ordem de antes.
  const savedOrders = useRef<[AccountOrderProvider, string[]][]>([]);
  const saveOrder = useSaveAccountOrder(server, (provider, order) => {
    savedOrders.current.push([provider, order]);
    if (alive.current) setCredentials((prev) => withAccountOrder(prev, provider, order));
  }, setActionError);

  const agyTarget = useRef('');
  const loadAgy = useCallback(async (target: Server | null) => {
    const generationNow = ++agyGeneration.current;
    if (!target) { setAgy(null); setAgyError(''); agyTarget.current = ''; return; }
    // Outra máquina: a lista da anterior não pode ficar à mostra com ações apontando para ela.
    const key = `${target.id}|${target.baseUrl}`;
    if (agyTarget.current !== key) { setAgy(null); agyTarget.current = key; }
    try {
      const next = await getAntigravityAccountsForServer(target);
      if (!alive.current || generationNow !== agyGeneration.current) return;
      setAgy(next);
      setAgyError('');
      const pending = termsAfterLogin.current ? next.contas.find((account) => account.padrao && account.termos_aceitos === false) : undefined;
      termsAfterLogin.current = false;
      if (pending) {
        // A página segue no painel dos Termos: o que a folha guardou (tentativa concluída, conta criada) não pode
        // reaparecer no próximo Entrar.
        const open = keptGet<{ accountId?: string } | null>(k('agyLogin'), null);
        if (open) abandonAntigravityLogin(target, open.accountId);
        setAgyLogin(null);
        setAgyTerms(pending);
      }
    } catch (cause: unknown) {
      if (!alive.current || generationNow !== agyGeneration.current) return;
      termsAfterLogin.current = false;
      // Servidor sem a rota é de antes do Antigravity: a lista segue sem ele.
      if ((cause as { status?: number } | null)?.status === 404) { setAgy(null); setAgyError(''); return; }
      setAgyError(cause instanceof Error ? cause.message : String(cause));
    }
  }, []);

  const loadOpenCode = useCallback(async (target: Server | null) => {
    const generationNow = ++openCodeGeneration.current;
    if (!target || target.invite) { setOpenCode(null); setOpenCodeError(''); return; }
    try {
      const next = await getOpenCodeProviders(target, false);
      if (!alive.current || generationNow !== openCodeGeneration.current) return;
      setOpenCode(next.providers);
      setOpenCodeError('');
    } catch (cause: unknown) {
      if (!alive.current || generationNow !== openCodeGeneration.current) return;
      if ((cause as { status?: number } | null)?.status === 404) { setOpenCode(null); setOpenCodeError(''); return; }
      // A lista de antes fica: a falha não quer dizer que as contas saíram.
      setOpenCode((now) => now ?? []);
      setOpenCodeError(m.opencode_providers_list_failed({ reason: cause instanceof Error ? cause.message : String(cause) }));
    }
  }, []);

  const load = useCallback(async (target: typeof server, force = false, propagate = false) => {
    if (!alive.current) return;
    const generationNow = ++generation.current;
    controller.current?.abort();
    const nextController = new AbortController();
    controller.current = nextController;
    savedOrders.current = [];
    setError('');
    void loadAgy(target);
    void loadOpenCode(target);
    if (!target) {
      setLoading(false);
      return;
    }
    setLoading(true);
    try {
      const [codex, credential] = await Promise.allSettled([
        getCodexAccountsForServer(target, nextController.signal),
        getCredentialsForServer(target, force, nextController.signal),
      ]);
      if (generationNow !== generation.current || nextController.signal.aborted) return;
      const reason = (cause: unknown) => cause instanceof Error ? cause.message : m.codex_ui_login_error();
      // Uma leitura que falha não esconde a outra: fica o que já estava na tela, com o motivo.
      if (codex.status === 'fulfilled') setAccounts(codex.value);
      if (credential.status === 'fulfilled') setCredentials(savedOrders.current.reduce((list, [provider, order]) => withAccountOrder(list, provider, order), credential.value));
      setError([
        credential.status === 'rejected' ? `${m.mobile_accounts_credentials_error()} ${reason(credential.reason)}` : '',
        codex.status === 'rejected' ? `${m.mobile_accounts_codex_error()} ${reason(codex.reason)}` : '',
      ].filter(Boolean).join('\n'));
      if (propagate && credential.status === 'rejected') throw new Error(reason(credential.reason));
    } finally {
      if (generationNow === generation.current && !nextController.signal.aborted) setLoading(false);
    }
  }, [loadAgy, loadOpenCode]);

  const engines = useEngines(server, () => load(server));
  const proxy = useProxyUpdate(server);
  const proxyVersion = managedVersion(proxy.install);
  // A versão do proxy do Hangar vai na linha do modelo que ele serve.
  const proxyNote = (engine: string | undefined) =>
    proxyVersion && engine && engines.data?.motores[engine]?.cliproxy_accounts ? m.mobile_accounts_proxy_version({ version: proxyVersion }) : '';
  const refreshQuota = useCallback(() => load(server, true), [load, server]);
  const refreshClaude = useCallback(() => load(server, true, true), [load, server]);
  useEffect(() => {
    alive.current = true;
    setNewClaude(false);
    setAgyTerms(null);
    termsAfterLogin.current = false;
    void load(server);
    return () => {
      alive.current = false;
      controller.current?.abort();
      generation.current++;
    };
  }, [load, server?.id, server?.baseUrl, server?.token]);

  const selected = loginAccount === null ? null : accounts.find((account) => account.id === loginAccount) ?? null;
  const accountForCredential = (credential: Credencial) => {
    if (credential.tipo !== 'codex') return null;
    return accounts.find((account) => account.id === credential.codex_account || account.credential_id === credential.id) ?? null;
  };
  // A conta Codex não traz a causa da falha; a linha da credencial dela traz.
  // Email e plano têm lugar próprio na linha; a descrição fica com o resto.
  const accountStatus = (account: CodexAccount, credential?: Credencial) => {
    const auth = account.auth;
    if (auth.status === 'connected') return { email: auth.email ?? '', plan: capitalize(auth.plan), description: auth.email ? '' : m.codex_ui_account() };
    const description = auth.status === 'disconnected' ? m.contas_nao_conectada()
      : codexCliAusente(account) ? m.codex_ui_cli_ausente()
      : (credential && motivoLoginIndisponivel(credential)) || m.codex_ui_unknown();
    return { email: '', plan: '', description };
  };
  const groupForAccount = (account: CodexAccount): CredentialGroup => (
    account.auth.method === 'oauth' ? 'subscription' : account.auth.method === 'api_key' ? 'api_key' : 'unknown'
  );
  const canSignIn = (account: CodexAccount) => account.auth.status !== 'connected' && !codexCliAusente(account);
  const credentialStatus = (credential: Credencial, title: string) => {
    const auth = credentialAuth(credential);
    const naoConferido = motivoLoginIndisponivel(credential);
    const only = (description: string) => ({ email: '', plan: '', description });
    if (auth === 'unknown') return only(codexCliAusente(credential) ? m.codex_ui_cli_ausente() : naoConferido ?? m.codex_ui_unknown());
    if (auth === 'none' || credential.login?.loggedIn === false) return only(m.contas_nao_conectada());
    if (auth === 'api_key') return only(m.contas_tipo_chave());
    const email = credential.login?.email ?? '';
    const name = credential.apelido || credential.nome_natural || credential.nome;
    const parts = email || name === title ? [] : [name];
    // Sem a causa, o nome sozinho parece login conferido.
    if (naoConferido) parts.push(naoConferido);
    else if (credential.login?.refreshExpiresAt != null) {
      const dias = Math.ceil((credential.login.refreshExpiresAt - Date.now() / 1000) / 86400);
      parts.push(dias > 0 ? m.contas_login_vence({ n: dias }) : m.contas_login_vencido());
    }
    return { email, plan: capitalize(credential.login?.plano), description: parts.join(' · ') };
  };
  // Só conta adicional (~/.codex-<nome>); a padrão é o ~/.codex da máquina e o backend recusa.
  const removeAccount = (account: CodexAccount) => {
    if (!server) return;
    const s = server;
    if (deleting.has(account.id)) return;
    const remove = (keepTranscripts: boolean) => {
      // Segundo toque enquanto a pasta é apagada mandaria outro DELETE da mesma conta.
      if (!alive.current || deletingNow(account.id)) return;
      setActionError('');
      setDeleting((prev) => new Set(prev).add(account.id));
      // O resultado chega mesmo com a tela fechada: o aviso aparece e o erro fica para a volta.
      deleteCodexAccountForServer(s, account.id, keepTranscripts)
        .then((result) => {
          // Trocou de máquina no meio: o aviso é da anterior e não aparece.
          const now = useServers.getState().active();
          if (now && serverScope(now) === serverScope(s)) Alert.alert(accountDeletedNotice(account.name, keepTranscripts, result));
          if (alive.current) load(s);
        })
        .catch((cause: unknown) => { setActionError(cause instanceof Error ? cause.message : m.codex_account_delete_failed()); })
        .finally(() => {
          setDeleting((prev) => {
            const next = new Set(prev);
            next.delete(account.id);
            return next;
          });
        });
    };
    // Alerta nativo não tem caixa de marcar: guardar as conversas é o botão preferido.
    Alert.alert(m.contas_apagar_pergunta({ nome: account.name }), m.contas_apagar_opcoes_desc(), [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.contas_apagar_com_conversas(), style: 'destructive', onPress: () => remove(false) },
      { text: m.contas_apagar_juntando(), isPreferred: true, onPress: () => remove(true) },
    ]);
  };
  const agyFor = (credential: Credencial) => credential.tipo === 'antigravity'
    ? agy?.contas.find((account) => account.credencial === credential.id) : undefined;
  // O e-mail vem do log do próprio agy, e o servidor só o manda para a conta com login.
  const agyStatus = (account: AntigravityAccount | undefined, loggedIn?: boolean | null) => {
    const parts = [providerName('antigravity'), antigravityLoginText(account ? account.logado : loggedIn)];
    // Termos só existem na padrão; a adicional abre sem terminal e não os oferece.
    if (account?.padrao && !account.termos_aceitos) parts.push(m.mobile_antigravity_terms_pending());
    if (account?.em_uso) parts.push(m.mobile_antigravity_in_use());
    if (agy && !agy.instalado) parts.push(m.erro_agy_ausente());
    return { email: account?.email ?? '', plan: '', description: parts.join(' · ') };
  };
  const agyCanSignIn = (account: AntigravityAccount | undefined) => !!account && !!agy?.instalado && account.logado !== true;
  const agyBusyKey = (account: AntigravityAccount) => `agy:${account.id}`;
  const rowAction = (key: string, run: () => Promise<unknown>, failure: (cause: unknown) => string) => {
    if (deletingNow(key)) return;
    setActionError('');
    setDeleting((prev) => new Set(prev).add(key));
    run()
      .catch((cause: unknown) => { setActionError(failure(cause)); })
      .finally(() => {
        setDeleting((prev) => {
          const next = new Set(prev);
          next.delete(key);
          return next;
        });
      });
  };
  const agyAction = (account: AntigravityAccount, run: () => Promise<unknown>, failure: string) => {
    if (!server) return;
    const s = server;
    rowAction(agyBusyKey(account), () => run().then(() => { if (alive.current) void load(s); }),
      (cause) => `${failure}${cause instanceof Error ? `: ${cause.message}` : ''}`);
  };
  const signOutAgy = (account: AntigravityAccount) => {
    if (!server) return;
    const s = server, nome = antigravityAccountLabel(account);
    Alert.alert(m.contas_sair_pergunta({ nome }), undefined, [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.contas_sair(), style: 'destructive', onPress: () => agyAction(account, () => signOutAntigravityAccountForServer(s, account.id), m.contas_sair_erro()) },
    ]);
  };
  // Só adicional: a pasta inteira sai, com as conversas do agy nela.
  const removeAgy = (account: AntigravityAccount) => {
    if (!server || account.padrao) return;
    const s = server, nome = antigravityAccountLabel(account);
    Alert.alert(m.contas_apagar_pergunta({ nome }), m.contas_apagar_conversas_aviso(), [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.contas_apagar_com_conversas(), style: 'destructive', onPress: () => agyAction(account, () => deleteAntigravityAccountForServer(s, account.id), m.mobile_antigravity_delete_failed()) },
    ]);
  };
  // Saída do painel dos Termos quando ele falha: a sessão do agy abre na casa da máquina (a pasta-mãe do ~/.gemini).
  const openAgyTermsInTerminal = async (account: AntigravityAccount) => {
    if (!server) return;
    const home = account.pasta.replace(/[\\/][^\\/]+[\\/]?$/, '');
    try {
      const session = await createSessionForServer(server, { name: 'agy-termos', cwd: home, provider: 'antigravity', headless: false });
      // A tela desmontou (troca de servidor): navegar agora tiraria a pessoa do servidor novo.
      if (!alive.current) return;
      router.push(`/s/${server.id}/${session.name}` as never);
    } catch (error) {
      if (!alive.current) return;
      Alert.alert(m.mobile_antigravity_accept_terms(), error instanceof Error ? error.message : String(error));
    }
  };
  const disconnectOpenCodeAccount = (name: string, id: string, shared?: string | null) => {
    if (!server) return;
    const s = server;
    Alert.alert(m.opencode_providers_disconnect_ask({ name }),
      [m.opencode_providers_disconnect_note(), shared ? m.opencode_providers_disconnect_shared({ name: shared }) : ''].filter(Boolean).join('\n\n'), [
      { text: m.comum_cancelar(), style: 'cancel' },
      // Relida também na falha: sem resposta, a conta pode ter saído.
      { text: m.opencode_providers_disconnect(), style: 'destructive', onPress: () => rowAction(`opencode:${id}`,
        () => disconnectOpenCode(s, id).finally(() => { if (alive.current) void loadOpenCode(s); }), (cause) => cause instanceof Error ? cause.message : String(cause)) },
    ]);
  };
  // Outra conta no lugar da folha aberta: a tentativa da anterior ficaria sem quem a lesse ou cancelasse.
  const openAgyLogin = (next: { accountId?: string }) => {
    const was = keptGet<{ accountId?: string } | null>(k('agyLogin'), null);
    if (server && was && was.accountId !== next.accountId) abandonAntigravityLogin(server, was.accountId);
    setAgyLogin(next);
  };
  const startLogin = (accountId?: string) => {
    if (!server) return;
    setNewLogin(accountId === undefined);
    setLoginAccount(accountId ?? '');
  };
  const matchedAccountIds = new Set(
    credentials.map(accountForCredential).filter((id): id is CodexAccount => id !== null).map((account) => account.id),
  );
  const built: IdentityRow[] = [
    ...credentials.filter(credential => credential.tipo !== 'cliproxy').map((credential): IdentityRow => {
      const account = accountForCredential(credential);
      const google = agyFor(credential);
      // O nome natural da padrão vem do servidor em português; o apelido dado pela pessoa vence.
      const title = account?.name ?? (google && !credential.apelido ? antigravityAccountLabel(google) : credential.nome ?? credential.nome_natural);
      const group = credentialGroup(credential);
      const status = account ? accountStatus(account, credential)
        : credential.tipo === 'antigravity' ? agyStatus(google, credential.login?.loggedIn) : credentialStatus(credential, title);
      const engineName = credential.tipo === 'chave' && credential.id.startsWith('chave:') ? credential.id.slice(6) : undefined;
      const motor = engineName ? engines.data?.motores[engineName] : undefined;
      const bound = motor?.cliproxy_bound_account;
      const binding = bound ? [bound.email || bound.label, bound.plan].filter(Boolean).join(' · ')
        : motor?.cliproxy_binding || motor?.cliproxy_accounts ? motor.cliproxy_binding_error || m.cliproxy_no_bound_account() : '';
      return {
        key: `credential:${credential.id}`, group, title, ...status,
        description: group === 'claude_engine'
          ? [m.accounts_list_runs_in_claude_code(), proxyNote(engineName), binding || status.description, motor?.cliproxy_warning].filter(Boolean).join(' · ')
          : status.description,
        provider: providerOf(credential, account),
        active: credential.ativa,
        account,
        credential,
        engineName,
        antigravity: google ?? null,
        place: accountPlace(credentials, credential),
        canSignIn: google ? agyCanSignIn(google) : !!account && canSignIn(account),
        subject: { ...credential, nome: title, login: status.email ? { ...credential.login, estado: credential.login?.estado ?? 'ok', email: status.email } : credential.login },
      };
    }),
    ...accounts
      .filter((account) => !matchedAccountIds.has(account.id))
      .map((account): IdentityRow => {
        const status = accountStatus(account);
        return {
          key: `account:${account.id}`, group: groupForAccount(account), title: account.name, ...status,
          provider: 'codex', active: false, account, credential: null, canSignIn: canSignIn(account),
          subject: { tipo: 'codex', nome: account.name, nome_natural: account.name, ativa: false, cota: null,
            login: status.email ? { estado: 'ok', email: status.email } : null },
        };
      }),
    ...(agy?.contas ?? [])
      .filter((google) => !credentials.some((credential) => credential.id === google.credencial))
      .map((google): IdentityRow => {
        const title = antigravityAccountLabel(google);
        const status = agyStatus(google);
        return {
          key: `antigravity:${google.id}`, group: 'subscription', title, ...status,
          provider: 'antigravity', active: false, account: null, credential: null, antigravity: google, canSignIn: agyCanSignIn(google),
          subject: { tipo: 'antigravity', nome: title, nome_natural: title, ativa: false, cota: null,
            login: status.email ? { estado: 'ok', email: status.email } : null },
        };
      }),
    ...(engines.ready ? Object.entries(engines.data!.motores)
      .filter(([name]) => !credentials.some(c => c.id === `chave:${name}`))
      .map(([name, engine]): IdentityRow => ({ key: `engine:${name}`, group: 'claude_engine', title: engine.label || name,
        email: '', plan: '', description: [m.accounts_list_runs_in_claude_code(), proxyNote(name), engine.model, engine.base_url].filter(Boolean).join(' · '),
        provider: '', active: false, account: null, credential: null, engineName: name, canSignIn: false,
        subject: { tipo: 'chave', nome: engine.label || name, nome_natural: name, ativa: false, cota: null, login: null } })) : []),
    ...(openCode ?? []).flatMap((provider) => provider.connections.map((connection): IdentityRow => {
      // Duas contas no mesmo provedor só se distinguem pelo nome que o OpenCode deu a cada uma.
      const email = provider.connections.length > 1 && connection.type !== 'env' ? connection.label ?? '' : '';
      return {
        key: `opencode:${provider.id}:${connection.id ?? connection.label}`, group: 'api_key', title: provider.name, email, plan: '',
        description: m.opencode_providers_row({ how: openCodeVia(connection) }), provider: openCodeGlyph(provider.id),
        active: false, account: null, credential: null, canSignIn: false, openCode: { provider: provider.id, connection,
          canChangeKey: connection.type === 'key' && provider.methods.some((method) => method.type === 'key') },
        subject: { tipo: 'chave', nome: provider.name, nome_natural: provider.id, ativa: false, cota: null, login: email ? { estado: 'ok', email } : null },
      };
    })),
  ];
  // Linha que não mudou mantém o mesmo objeto: o memo do AccountRow só redesenha a que mudou.
  const nextCache = new Map<string, { sig: string; row: IdentityRow }>();
  const rows = GROUP_ORDER.flatMap((group) => built.filter((row) => row.group === group)).map((row) => {
    const sig = JSON.stringify(row);
    const old = rowCache.current.get(row.key);
    const kept = old?.sig === sig ? old.row : row;
    nextCache.set(row.key, { sig, row: kept });
    return kept;
  });
  rowCache.current = nextCache;
  const counts = Object.fromEntries(ACCOUNT_FILTERS.map((f) => [f, rows.filter((row) => accountInFilter(row.subject, f)).length])) as Record<AccountFilter, number>;
  const visible = sortAccounts(
    rows.filter((row) => accountInFilter(row.subject, filter) && accountMatches(row.subject, term))
      .map((row) => ({ nome: row.subject.nome, cota: row.subject.cota, ativa: row.subject.ativa, row })),
    sort,
  ).map((item) => item.row);
  const windows = [...new Set<string>(credentials.flatMap((c) => c.cota?.estado === 'lida' ? c.cota.janelas.map((w) => w.rotulo) : []))]
    .sort((a, b) => windowRank(a) - windowRank(b));
  const sortOptions: SortOption[] = [
    { key: 'name', label: m.accounts_list_sort_name() },
    ...windows.map((label) => ({ key: label, label: windowLabel(label) })),
    ...(windows.includes('7d') ? [{ key: 'reset', label: m.accounts_list_sort_reset() }] : []),
  ];
  // A ordem salva continua escolhível mesmo quando a janela dela sumiu da lista.
  if (sort && !sortOptions.some((o) => o.key === sort.key)) {
    sortOptions.push({ key: sort.key, label: sort.key === 'reset' ? m.accounts_list_sort_reset() : windowLabel(sort.key) });
  }
  handlersNow.current = {
    signIn: (id) => startLogin(id),
    remove: (account) => removeAccount(account),
    editEngine: (name) => engines.setEditing(name),
    removeEngine: (name) => engines.remove(name),
    refreshClaude: () => refreshClaude(),
    antigravitySignIn: (id) => openAgyLogin({ accountId: id }),
    antigravitySignOut: (account) => signOutAgy(account),
    antigravityRemove: (account) => removeAgy(account),
    antigravityTerms: (account) => setAgyTerms(account),
    openCodeOpen: (provider, connection) => setOpenCodeTarget({ provider, connection }),
    // Com endereço, a conta continua valendo: outro login deixaria duas.
    openCodeSignIn: (provider, connection) => {
      if (!connection.problem_url) { setOpenCodeTarget({ provider, connection }); return; }
      Linking.openURL(connection.problem_url).catch((cause: unknown) => setActionError(cause instanceof Error ? cause.message : String(cause)));
    },
    openCodeDisconnect: (name, connection) => { if (connection.id) disconnectOpenCodeAccount(name, connection.id, connection.shared); },
    saveOrder,
  };
  // Mesma lista enquanto a ordem não muda: a linha memorizada não redesenha.
  const orders = useMemo(() => ({ claude: orderedAccounts(credentials, 'claude'), codex: orderedAccounts(credentials, 'codex'),
    antigravity: orderedAccounts(credentials, 'antigravity') }), [credentials]);
  const orderFor = (credential: Credencial | null) => {
    const provider = server?.invite ? null : accountOrderProvider(credential);
    return provider && credentials.filter((c) => c.tipo === provider).length > 1 ? orders[provider] : null;
  };
  const tourRow = visible.find((row) => orderFor(row.credential));
  // Entrada escalonada só na primeira lista pintada; quem aparece depois (filtro, busca) só surge.
  const firstPaint = !painted.current && visible.length > 0;
  useEffect(() => { if (visible.length) painted.current = true; });
  const actions: PageAction[] = [{ icon: 'RefreshCw', label: m.contas_atualizar(), onPress: () => { load(server); void engines.reload(); void proxy.reload(); } }];
  if (server && engines.ready) actions.push({ label: m.mobile_accounts_engine_new(), onPress: () => engines.setEditing('') });
  // O rótulo já traz o "+"; ícone repetiria o sinal.
  if (server) {
    actions.push({ label: m.contas_nova(), onPress: () => startLogin() });
    actions.push({ label: m.mobile_accounts_claude_add(), onPress: () => setNewClaude(true), disabled: loading });
    // A folha pergunta: entrar na padrão ou criar uma adicional.
    if (agy?.instalado) actions.push({ label: m.mobile_accounts_antigravity_add(), onPress: () => openAgyLogin({}) });
    if (openCode) actions.push({ label: m.opencode_providers_add_short(), onPress: () => setOpenCodeTarget({}) });
  }

  return (
    <Pagina>
      <PageHeader subtitle={m.contas_descricao()} actions={actions} />
      {server ? (
        <SectionCard icon="Server" title={server.label} subtitle={`${m.maquinas_titulo()} · ${server.baseUrl}`} />
      ) : (
        <InfoNotice text={m.maquinas_vazio()} />
      )}
      {server ? <ProxyCard state={proxy} onConnect={() => setCliproxyWizard(true)} /> : null}
      {loading ? <Text style={styles.muted}>{m.comum_carregando()}</Text> : null}
      {error ? <Text accessibilityRole="alert" style={styles.error}>{error}</Text> : null}
      {actionError ? <Text accessibilityRole="alert" style={styles.error}>{actionError}</Text> : null}
      {agyError ? <Text accessibilityRole="alert" style={styles.error}>{m.mobile_antigravity_accounts_error()} {agyError}</Text> : null}
      {openCodeError && !openCode?.length ? <Text accessibilityRole="alert" style={styles.error}>{openCodeError}</Text> : null}
      {server ? <EngineStatus state={engines} /> : null}
      {server ? <ResetFeedback server={server} credentialIds={credentials.map(c => c.id)} onDefinitive={refreshQuota} /> : null}

      {server && rows.length ? (
        <View style={styles.toolbar}>
          <ScrollView horizontal showsHorizontalScrollIndicator={false} keyboardShouldPersistTaps="handled">
            <FilterChips value={filter} counts={counts} onChange={setFilter} />
          </ScrollView>
          <AccountSearch value={term} onChange={setTerm} />
          <View style={styles.sortLine}><SortControl sort={sort} options={sortOptions} onChange={setSort} /></View>
        </View>
      ) : null}
      {server && (rows.length || (!loading && !error && !engines.loading)) ? (
        <SectionCard>
          {visible.map((row, index) => (
            <AccountRow key={row.key} row={row} term={term} enterIndex={firstPaint ? index : null} server={server} order={orderFor(row.credential)} tour={row === tourRow}
              busy={(!!row.account && deleting.has(row.account.id)) || (!!row.openCode && deleting.has(`opencode:${row.openCode.connection.id}`)) || (!!row.antigravity && deleting.has(agyBusyKey(row.antigravity)))}
              engineReady={!!row.engineName && engines.ready && !!engines.data?.motores[row.engineName]}
              engineBusy={!!row.engineName && engines.deleting.has(row.engineName)} handlers={handlers} />
          ))}
          {!visible.length ? (
            <Text style={styles.empty}>{term.trim() ? m.accounts_list_search_empty({ term: term.trim() }) : m.accounts_list_empty()}</Text>
          ) : null}
        </SectionCard>
      ) : null}
      {visible.some((row) => row.provider === 'antigravity' && !row.credential?.cota) ? <Text style={styles.muted}>{m.mobile_antigravity_no_quota()}</Text> : null}
      {server && agyLogin ? (
        <AntigravityContaLogin key={JSON.stringify([server.id, server.baseUrl, server.token, agyLogin.accountId ?? ''])} server={server}
          accounts={agy?.contas ?? []} accountId={agyLogin.accountId}
          onComplete={(accountId) => {
            if (accountId === 'default') termsAfterLogin.current = true;
            void load(server);
          }} onClose={() => { setAgyLogin(null); void load(server); }} />
      ) : null}
      {server && openCodeTarget ? (
        <OpenCodeProviderSheet server={server} target={openCodeTarget} onChanged={(warning) => { setActionError(warning ?? ''); void loadOpenCode(server); }} onClose={() => setOpenCodeTarget(null)}
          onOpenAgents={() => { setOpenCodeTarget(null); router.push('/config/harnesses' as never); }} />
      ) : null}
      {server && agyTerms ? (
        <AntigravityTermos key={JSON.stringify([server.id, server.baseUrl, server.token])} server={server}
          onDone={() => { setAgyTerms(null); void load(server); }}
          onSignIn={() => { setAgyTerms(null); openAgyLogin({ accountId: 'default' }); }}
          onOpenTerminal={() => { const account = agyTerms; setAgyTerms(null); void openAgyTermsInTerminal(account); }}
          onClose={() => setAgyTerms(null)} />
      ) : null}
      {server && engines.editing !== null && engines.data ? (
        <Suspense fallback={<Text style={styles.muted}>{m.comum_carregando()}</Text>}>
          <EngineEditor key={engines.editing} keep={engines.editorKey} server={server} name={engines.editing || undefined}
            engine={engines.editing ? engines.data.motores[engines.editing] : undefined} names={Object.keys(engines.data.motores)}
            onSaved={engines.saved} onClose={() => engines.setEditing(null)}
            onCliproxy={() => { engines.setEditing(null); setCliproxyWizard(true); }} />
        </Suspense>
      ) : null}
      {server && cliproxyWizard ? (
        <Suspense fallback={<Text style={styles.muted}>{m.comum_carregando()}</Text>}>
          <CliproxyWizard server={server} names={Object.keys(engines.data?.motores ?? {})}
            onSaved={engines.saved} onClose={() => { setCliproxyWizard(false); void proxy.reload(); }} />
        </Suspense>
      ) : null}

      {server && newClaude ? (
        <ClaudeAccountCreate server={server} credentials={credentials} onChanged={refreshClaude} onClose={() => setNewClaude(false)} />
      ) : null}
      {selected || newLogin ? (
        <SectionCard
          icon="LogIn"
          title={selected?.name ?? m.novacred_codex_nome()}
          extra={<Pill label={m.login_fechar()} onPress={() => {
            if (server) forgetCodexLogin(server, selected?.id);
            setLoginAccount(null);
            setNewLogin(false);
          }} />}
        >
          {server ? (
            <View style={styles.login}>
              <CodexContaLogin
                server={server}
                accountId={selected?.id}
                onComplete={() => { void load(server); }}
              />
            </View>
          ) : null}
        </SectionCard>
      ) : null}
    </Pagina>
  );
}

const styles = StyleSheet.create((theme) => ({
  muted: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted, paddingHorizontal: theme.base.space[1] },
  error: { fontSize: theme.base.text.sm, color: theme.tokens.status.error, paddingHorizontal: theme.base.space[1] },
  toolbar: { gap: theme.base.space[2] },
  sortLine: { flexDirection: 'row' },
  empty: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted, textAlign: 'center', padding: theme.base.space[6] },
  login: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[4] },
}));
