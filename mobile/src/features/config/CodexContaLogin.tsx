import { useEffect, useRef } from 'react';
import { AppState, Pressable, Text, TextInput, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import * as Linking from 'expo-linking';
import * as Clipboard from 'expo-clipboard';
import { createCodexAccountForServer, prepareCodexAccountForServer, getCodexPreparationForServer,
  startCodexAccountLoginForServer, getCodexAccountLoginForServer, cancelCodexAccountLoginForServer,
  getCodexAccountsForServer, codexAccountIssueText, codexAccountMessage, contaCodexParaEntrar,
  type Server, type CodexAccount, type CodexLoginAttempt } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { keptClear, keptGet, keptKey, keptSince, keptTurn, serverScope, useKept, useKeptPage } from './keptState';

/** Esquece o que ficou guardado do login desta conta (folha fechada de propósito). */
export function forgetCodexLogin(server: Server, accountId?: string) {
  keptClear(keptKey('codex-login', serverScope(server), `${accountId ?? ''}:`));
  // O pedido em voo da folha fechada perde a vez: não regrava tentativa, erro nem "ocupado" nem conclui.
  keptTurn(keptKey('codex-login', serverScope(server), `${accountId ?? ''}:turn`));
}

export function CodexContaLogin({ server, accountId, onComplete }: {
  server: Server; accountId?: string; onComplete: () => void;
}) {
  // Criar a conta, preparar e abrir o login seguem com a tela fechada; o passo e o erro ficam guardados, e voltar
  // retoma a leitura da tentativa, que o servidor guarda pela conta.
  const k = useKeptPage('codex-login', serverScope(server));
  const kk = (field: string) => k(`${accountId ?? ''}:${field}`);
  const [name, setName] = useKept(kk('name'), '');
  const [account, setAccount] = useKept(kk('account'), accountId);
  const [attempt, setAttempt] = useKept<CodexLoginAttempt | null>(kk('attempt'), null);
  const [sync, setSync] = useKept<CodexAccount['sync'] | null>(kk('sync'), null);
  const [busy, setBusy] = useKept(kk('busy'), false);
  const [error, setError] = useKept(kk('error'), '');
  // Falha de leitura, à parte da falha de ação: a leitura seguinte que der certo só apaga a dela.
  const [readError, setReadError] = useKept(kk('readError'), '');
  const mounted = useRef(true);
  // Voltou com a criação ou o preparo em curso: quando terminarem, começa a ler a tentativa aberta.
  const waitOp = useRef(false);
  const controller = useRef(new AbortController());
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const complete = useRef(onComplete);
  complete.current = onComplete;
  const fail = (e: unknown) => e instanceof Error ? e.message : m.codex_ui_login_error();
  const stop = () => { clearTimeout(timer.current); controller.current.abort(); controller.current = new AbortController(); return keptTurn(kk('turn')); };

  function show(next: CodexLoginAttempt | null) {
    setAttempt(next);
    if (next?.status === 'completed') complete.current();
  }
  // Só lê com a tela aberta: fechada, a tentativa continua no servidor e a leitura recomeça ao voltar.
  async function read(s: Server, id: string, current: () => boolean, signal: AbortSignal) {
    clearTimeout(timer.current);
    if (!mounted.current) return;
    try {
      const next = await getCodexAccountLoginForServer(s, id, signal);
      if (!current()) return;
      setReadError(''); show(next);
      if (next?.status === 'waiting' && mounted.current) timer.current = setTimeout(() => void read(s, id, current, signal), 1000);
    } catch (e) { if (current()) setReadError(fail(e)); }
  }
  // "Adicionar conta" com a padrao ainda sem login = entrar NELA, sem nome nem conta extra.
  async function entrarNaPadrao(s: Server, current: () => boolean, signal: AbortSignal) {
    try {
      const id = contaCodexParaEntrar(await getCodexAccountsForServer(s, signal));
      if (!current() || !id) return;
      setAccount(id);
      void read(s, id, current, signal);
    } catch { /* lista indisponivel: segue criando conta nomeada, como antes */ }
  }
  useEffect(() => {
    mounted.current = true;
    const id = keptGet(kk('account'), accountId);
    const known = keptGet<CodexLoginAttempt | null>(kk('attempt'), null);
    if (keptGet(kk('busy'), false)) waitOp.current = true;
    else if (!known || known.status === 'waiting') {
      const current = stop(), signal = controller.current.signal;
      if (id) void read(server, id, current, signal);
      else void entrarNaPadrao(server, current, signal);
    }
    return () => { mounted.current = false; clearTimeout(timer.current); };
  }, [server.id, server.baseUrl, server.token, accountId]);
  useEffect(() => {
    if (busy || !waitOp.current) return;
    waitOp.current = false;
    if (!account || attempt?.status !== 'waiting') return;
    const current = stop();
    void read(server, account, current, controller.current.signal);
  }, [busy]);
  useEffect(() => {
    const listener = AppState.addEventListener('change', state => {
      if (state === 'active' && account && !busy && attempt?.status === 'waiting') {
        const current = stop();
        void read(server, account, current, controller.current.signal);
      }
    });
    return () => listener.remove();
  }, [server, account, busy, attempt?.status]);

  async function start() {
    if (busy) return;
    const s = server, current = stop(), signal = controller.current.signal;
    setBusy(true); setError(''); setReadError('');
    try {
      let id = account;
      if (!id) {
        const created = await createCodexAccountForServer(s, name.trim());
        // A conta já existe no servidor: mesmo sem a vez, o próximo Entrar entra nela em vez de criar outra, mas não
        // no lugar da conta que um pedido mais novo já escolheu.
        id = created.id;
        const mine = current(), made = id;
        setAccount((known) => (mine ? made : known ?? made));
        if (!mine) return;
      }
      const prepared = await prepareAccount(s, id, current, signal);
      if (!prepared || !current()) return;
      if (prepared.status !== 'ready') return;
      const next = await startCodexAccountLoginForServer(s, id);
      if (!current()) return;
      show(next);
      if (next.status === 'waiting' && mounted.current) timer.current = setTimeout(() => void read(s, id, current, signal), 1000);
    } catch (e) { if (current()) setError(fail(e)); }
    finally { if (current()) setBusy(false); }
  }
  async function prepareAccount(s: Server, id: string, current: () => boolean, signal: AbortSignal, force = false) {
    let prepared = force
      ? await prepareCodexAccountForServer(s, id, true)
      : await prepareCodexAccountForServer(s, id);
    if (!current()) return null;
    setSync(prepared);
    while (prepared.status === 'running') {
        await new Promise<void>(resolve => {
          const done = () => { clearTimeout(t); signal.removeEventListener('abort', done); resolve(); };
          const t = setTimeout(done, 1000); signal.addEventListener('abort', done, { once: true });
        });
        if (!current()) return;
        prepared = await getCodexPreparationForServer(s, id, signal);
        if (!current()) return;
        setSync(prepared);
    }
    return prepared;
  }
  async function reconcile() {
    if (!account || busy) return;
    const s = server, id = account, current = stop(), signal = controller.current.signal;
    setBusy(true); setError('');
    try {
      const prepared = await prepareAccount(s, id, current, signal, true);
      if (prepared && prepared.status !== 'ready') {
        setError(prepared.issues.map(codexAccountMessage).join('\n') || m.codex_ui_prepare_error());
      }
    } catch (e) { if (current()) setError(fail(e)); }
    finally { if (current()) setBusy(false); }
  }
  async function cancel() {
    if (!account || !attempt || busy) return;
    const s = server, id = account, attemptId = attempt.attempt_id, current = stop();
    setBusy(true); setError('');
    try {
      const next = await cancelCodexAccountLoginForServer(s, id, attemptId);
      if (current()) show(next);
    } catch (e) { if (current()) setError(fail(e)); }
    finally { if (current()) setBusy(false); }
  }
  async function external(copy: boolean) {
    const current = keptSince(kk('turn'));
    try {
      if (copy && attempt?.user_code) await Clipboard.setStringAsync(attempt.user_code);
      else {
        const url = new URL(attempt?.verification_url ?? '');
        if (url.protocol !== 'https:' || !url.hostname || url.username || url.password) throw new Error(m.codex_ui_login_error());
        await Linking.openURL(url.href);
      }
    } catch (e) { if (current()) setError(fail(e)); }
  }
  const button = (label: string, action: () => void, disabled = busy) => (
    <Pressable accessibilityRole="button" accessibilityLabel={label} disabled={disabled} onPress={action} style={styles.button}><Text style={styles.text}>{label}</Text></Pressable>
  );
  return <View style={styles.root}>
    <Text style={styles.text}>{m.codex_ui_oauth()}</Text>
    {!account ? <TextInput accessibilityLabel={m.novacred_nome_conta()} placeholder={m.novacred_nome_conta()} value={name} onChangeText={setName} editable={!busy} autoCapitalize="none" style={styles.input} /> : null}
    {sync ? <Text style={styles.text}>{sync.status === 'running' ? m.codex_ui_preparing() : sync.status === 'ready' ? m.codex_ui_inherited() : m.codex_ui_prepare_error()}</Text> : null}
    {sync?.trust_pending ? <Text style={styles.text}>{m.harness_codex_confianca()}</Text> : null}
    {sync?.issues.map((issue, i) => <Text accessibilityRole="alert" style={styles.error} key={i}>{codexAccountIssueText(issue)}</Text>)}
    {attempt?.status === 'waiting' ? <>
      <Text style={styles.text}>{m.novacred_codex_aguardando()}</Text>
      {attempt.user_code ? <><Text selectable style={styles.text}>{attempt.user_code}</Text>{button(m.comum_copiar_codigo(), () => void external(true))}</> : null}
      {attempt.verification_url ? button(m.term_abrir_link(), () => void external(false)) : null}
      {button(m.codex_ui_cancel_login(), () => void cancel())}
      {error || readError ? button(m.novacred_codex_tentar(), () => { if (account) { const current = stop(); void read(server, account, current, controller.current.signal); } }) : null}
    </> : attempt?.status === 'completed' ? <Text style={styles.text}>{m.novacred_codex_concluido()}</Text> : <>
      {attempt?.error ? <Text accessibilityRole="alert" style={styles.error}>{codexAccountMessage(attempt.error)}</Text> : null}
      {attempt?.status === 'cancelled' ? <Text style={styles.text}>{m.codex_ui_cancelled()}</Text> : null}
      {button(busy ? m.codex_ui_preparing() : m.contas_entrar(), () => void start(), busy || (!account && !name.trim()))}
      {accountId && account !== 'default' ? button(m.harness_codex_reconciliar(), () => void reconcile()) : null}
    </>}
    {error ? <Text accessibilityRole="alert" style={styles.error}>{error}</Text> : null}
    {readError ? <Text accessibilityRole="alert" style={styles.error}>{readError}</Text> : null}
  </View>;
}
const styles = StyleSheet.create(theme => ({
  root: { gap: theme.base.space[2] },
  text: { color: theme.tokens.text.primary },
  error: { color: theme.tokens.status.error },
  button: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[3], borderWidth: 1, borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.md },
  input: { minHeight: 44, color: theme.tokens.text.primary, borderWidth: 1, borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3] },
}));
