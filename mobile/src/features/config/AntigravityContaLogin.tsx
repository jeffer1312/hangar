import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Alert, AppState, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as Linking from 'expo-linking';
import * as Clipboard from 'expo-clipboard';
import {
  antigravityLoginLink, cancelAntigravityLoginForServer, createAntigravityAccountForServer, getAntigravityLoginForServer,
  idContaCodex, startAntigravityLoginForServer, submitAntigravityLoginCodeForServer,
  type AntigravityAccount, type AntigravityLoginAttempt, type Server,
} from '@hangar/core';
import { Sheet } from '../../ui/Sheet';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { Pill } from './PageHeader';
import { SectionCard } from './SectionCard';
import { SettingsRow } from './SettingsRow';
import { useSettingsColors } from './colors';
import { keptClear, keptGet, keptKey, keptOnServerSwitch, keptSince, keptTurn, serverScope, useKept, useKeptPage } from './keptState';
import { useServers } from '../../stores/servers';
import { antigravityAccountLabel, antigravityLoginText } from '../accounts/antigravity';
import { announceAntigravitySignedIn } from '../accounts/antigravitySignal';
import * as m from '@hangar/core/src/paraglide/messages';

const POLL_MS = 1000;
const fail = (e: unknown) => e instanceof Error ? e.message : m.erro_desconhecido();
const running = (a: AntigravityLoginAttempt | null) => a?.estado === 'iniciando' || a?.estado === 'aguardando_codigo';

type Live = { server: Server; id: string; attemptId: string };
const switchId = (server: Server, accountId?: string) => `agy-login|${serverScope(server)}|${accountId ?? ''}`;

/**
 * Larga a folha de login desta conta: cancela a tentativa viva no servidor e esquece o que ficou guardado. Para quando
 * a folha não volta mais (outra máquina, outra conta no lugar, a página seguiu sozinha); sair da tela não chama isto.
 */
export function abandonAntigravityLogin(server: Server, accountId?: string) {
  keptOnServerSwitch(switchId(server, accountId), null);
  const key = (field: string) => keptKey('agy-login', serverScope(server), `${accountId ?? ''}:${field}`);
  // Início em voo perde a vez e cancela a tentativa que abrir.
  keptTurn(key('turn'));
  const live = keptGet<Live | null>(key('live'), null);
  keptClear(key(''));
  if (!live) return;
  void cancelAntigravityLoginForServer(live.server, live.id, live.attemptId).catch((e: unknown) => {
    Alert.alert(m.mobile_antigravity_login_title(), `${m.contas_login_servidor({ nome: live.server.label })}\n${fail(e)}`);
  });
}

/**
 * Login da conta Google pelo próprio agy: o servidor mostra o link do Google e escreve no processo o
 * código que a pessoa colar. O Hangar nunca vê o token. Sem `accountId`, a pessoa escolhe a padrão ou
 * cria uma adicional, que só abre sessão sem terminal.
 */
export function AntigravityContaLogin({ server, accounts, accountId, onComplete, onClose }: {
  server: Server;
  accounts: AntigravityAccount[];
  accountId?: string;
  /** Recebe o id da conta que entrou (a adicional criada aqui também). */
  onComplete: (accountId: string) => void | Promise<void>;
  onClose: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const defaultAccount = accounts.find((a) => a.padrao);
  // Sair da tela não cancela o login: a tentativa, o passo e o erro ficam guardados por servidor e conta, e
  // voltar relê o passo dela. O código digitado não fica.
  const k = useKeptPage('agy-login', serverScope(server));
  const kk = (field: string) => k(`${accountId ?? ''}:${field}`);
  const [target, setTarget] = useKept<'default' | 'new'>(kk('target'), defaultAccount?.logado === true ? 'new' : 'default');
  const [name, setName] = useKept(kk('name'), '');
  // A adicional criada nesta folha: repetir o login entra nela, sem criar outra.
  const [created, setCreated] = useKept<string | null>(kk('created'), null);
  const [attempt, setAttempt] = useKept<AntigravityLoginAttempt | null>(kk('attempt'), null);
  const [code, setCode] = useState('');
  const [sent, setSent] = useKept(kk('sent'), false);
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useKept<'start' | 'code' | 'cancel' | null>(kk('busy'), null);
  const [error, setError] = useKept(kk('error'), '');
  // Falha de leitura, à parte da falha de ação: a leitura seguinte que der certo só apaga a dela.
  const [readError, setReadError] = useKept(kk('readError'), '');
  const [liveNow, setLive] = useKept<Live | null>(kk('live'), null);
  const getLive = () => keptGet<Live | null>(kk('live'), null);
  const mounted = useRef(true);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const reader = useRef<AbortController | null>(null);
  const complete = useRef(onComplete);
  complete.current = onComplete;

  const stopReading = () => { clearTimeout(timer.current); reader.current?.abort(); reader.current = null; };

  function finish(next: AntigravityLoginAttempt) {
    const ended = getLive();
    setLive(null);
    if (next.estado !== 'concluido') { haptic.error(); return; }
    setError('');
    haptic.success();
    if (ended) announceAntigravitySignedIn(ended.server.id);
    void Promise.resolve().then(() => complete.current(ended?.id ?? accountId ?? 'default')).catch((e: unknown) => setError(fail(e)));
  }

  // `current`: a vez de quem pediu; com a tela fechada não lê, e voltar retoma.
  async function read(current: () => boolean) {
    const now = getLive();
    if (!now || !current() || !mounted.current) return;
    stopReading();
    const controller = new AbortController();
    reader.current = controller;
    try {
      const next = await getAntigravityLoginForServer(now.server, now.id, now.attemptId, controller.signal);
      if (!current() || controller.signal.aborted) return;
      setAttempt(next);
      setReadError('');
      if (running(next)) timer.current = setTimeout(() => void read(current), POLL_MS);
      else finish(next);
    } catch (e) {
      if (!current() || controller.signal.aborted) return;
      setReadError(fail(e));
      // 404: a tentativa acabou ou foi trocada por outra; insistir não traz ela de volta.
      if ((e as { status?: number } | null)?.status === 404) setLive(null);
      else timer.current = setTimeout(() => void read(current), POLL_MS * 3);
    } finally {
      if (reader.current === controller) reader.current = null;
    }
  }

  async function start() {
    if (keptGet(kk('busy'), null)) return;
    const s = { ...server };
    const current = keptTurn(kk('turn'));
    stopReading();
    setLive(null);
    setBusy('start'); setError(''); setReadError(''); setAttempt(null); setCode(''); setSent(false); setCopied(false);
    try {
      let id = accountId ?? created ?? (target === 'default' ? 'default' : '');
      if (!id) {
        const wanted = idContaCodex(name);
        if (!wanted || wanted === 'default') { setError(m.erro_nome_conta_invalido()); return; }
        id = (await createAntigravityAccountForServer(s, wanted)).id;
        if (!current()) return;
        setCreated(id);
      }
      const next = await startAntigravityLoginForServer(s, id);
      if (!current()) {
        void cancelAntigravityLoginForServer(s, id, next.attempt_id).catch(() => {});
        return;
      }
      // Com a tela aberta, o efeito de `liveNow` começa a ler; fechada, a leitura começa ao voltar.
      setLive({ server: s, id, attemptId: next.attempt_id });
      setAttempt(next);
    } catch (e) {
      if (current()) { setError(fail(e)); haptic.error(); }
    } finally {
      if (current()) setBusy(null);
    }
  }

  async function submit() {
    const now = getLive();
    if (!now || busy || sent) return;
    const value = code.trim();
    if (!value) { setError(m.erro_codigo_vazio()); return; }
    if (value.length > 4096 || /[\r\n\0]/.test(value)) { setError(m.erro_codigo_invalido()); return; }
    const current = keptSince(kk('turn'));
    setBusy('code'); setError('');
    try {
      await submitAntigravityLoginCodeForServer(now.server, now.id, now.attemptId, value);
      if (!current()) return;
      setSent(true);
      void read(current);
    } catch (e) {
      if (current()) { setError(fail(e)); haptic.error(); }
    } finally {
      if (current()) setBusy(null);
    }
  }

  async function cancel(dismissed = false) {
    if (busy === 'cancel') return;
    const now = getLive();
    keptTurn(kk('turn'));
    stopReading();
    if (now) {
      setBusy('cancel');
      try {
        await cancelAntigravityLoginForServer(now.server, now.id, now.attemptId);
      } catch (e) {
        // O processo de login pode ter ficado vivo no servidor: a pessoa precisa saber.
        if (dismissed) {
          Alert.alert(m.mobile_antigravity_login_title(), `${m.contas_login_servidor({ nome: now.server.label })}\n${fail(e)}`);
          close();
          return;
        }
        setBusy(null);
        // A tentativa segue viva no servidor: volta a ler o estado dela no próximo ciclo, com o erro à vista até lá.
        setReadError(fail(e));
        const current = keptSince(kk('turn'));
        timer.current = setTimeout(() => void read(current), POLL_MS);
        return;
      }
    }
    close();
  }

  // Fechar de propósito esquece o que estava guardado desta folha.
  function close() {
    keptClear(kk(''));
    onClose();
  }

  async function external(copy: boolean) {
    const link = antigravityLoginLink(attempt?.link);
    if (!link) { setError(m.mobile_accounts_claude_invalid_url()); return; }
    try {
      if (copy) {
        await Clipboard.setStringAsync(link);
        setCopied(true);
        haptic.success();
      } else await Linking.openURL(link);
    } catch (e) {
      setError(copy ? m.contas_login_copiar_erro() : fail(e));
    }
  }

  async function paste() {
    try {
      const text = await Clipboard.getStringAsync();
      if (text) setCode(text.trim());
    } catch (e) { setError(fail(e)); }
  }

  // Tentativa viva (aberta agora ou guardada de antes de sair): lê o passo dela até terminar.
  useEffect(() => {
    if (!liveNow) return;
    void read(keptSince(kk('turn')));
    return stopReading;
    // eslint-disable-next-line react-hooks/exhaustive-deps -- uma leitura por tentativa
  }, [liveNow?.attemptId]);

  useEffect(() => {
    mounted.current = true;
    // Trocar de servidor larga a tentativa, com a folha aberta ou já fechada; a folha que voltar assume o lugar desta.
    keptOnServerSwitch(switchId(server, accountId), () => abandonAntigravityLogin(server, accountId));
    // Voltar do navegador do aparelho: confere na hora em vez de esperar o próximo tique.
    const listener = AppState.addEventListener('change', (state) => {
      if (state === 'active' && getLive()) void read(keptSince(kk('turn')));
    });
    // Entrar numa conta já conhecida (linha da lista) começa sem pergunta; voltando com uma tentativa ou um
    // início em curso, segue nela.
    if (accountId && !getLive() && !keptGet(kk('busy'), null) && !keptGet(kk('attempt'), null)) void start();
    return () => {
      listener.remove();
      mounted.current = false;
      stopReading();
      // Sair da tela não cancela; trocar de máquina, sim: a folha desta não volta e ninguém leria a tentativa.
      const now = useServers.getState().active();
      if (!now || serverScope(now) !== serverScope(server)) abandonAntigravityLogin(server, accountId);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- uma vez por folha; o contas.tsx remonta por servidor
  }, []);

  const done = attempt?.estado === 'concluido';
  const failed = attempt?.estado === 'falhou';
  const waiting = attempt?.estado === 'aguardando_codigo';
  const tail = attempt?.saida?.filter((line) => line.trim()).at(-1);
  const choosing = !accountId && !created && !attempt;
  const wanted = idContaCodex(name);
  const signing = accountId ?? created ?? (target === 'default' ? 'default' : null);
  const known = signing ? accounts.find((a) => a.id === signing) : undefined;
  const title = known ? antigravityAccountLabel(known) : signing === 'default' ? m.mobile_antigravity_default_account() : created ?? m.mobile_antigravity_login_title();
  const option = (value: 'default' | 'new', label: string, description: string) => {
    const on = target === value;
    return (
      <Pressable accessibilityRole="radio" accessibilityState={{ checked: on, disabled: !!busy }} accessibilityLabel={`${label}. ${description}`}
        disabled={!!busy} onPress={() => { if (!on) { haptic.selection(); setTarget(value); setError(''); } }}
        style={({ pressed }) => [styles.option, { borderTopColor: c.border }, pressed && { opacity: 0.6 }]}>
        <View style={styles.optionTexts}>
          <Text style={[styles.optionTitle, { color: c.text }]}>{label}</Text>
          <Text style={[styles.optionDesc, { color: c.muted }]}>{description}</Text>
        </View>
        <Icon name={on ? 'CircleCheck' : 'Circle'} size={20} color={on ? c.accent : c.faint} />
      </Pressable>
    );
  };

  return (
    <Sheet open sizes={['large']} scrollable dismissible={!busy} onDismiss={() => void cancel(true)}>
      <KeyboardAvoidingView automaticOffset behavior="padding" style={styles.fill}>
        <ScrollView keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" contentContainerStyle={styles.root}>
          <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{title}</Text>
          <Text style={[styles.text, { color: c.muted }]}>{m.contas_login_servidor({ nome: server.label })}</Text>

          {choosing ? (
            <>
              <SectionCard>
                <View accessibilityRole="radiogroup">
                  {option('default', defaultAccount ? antigravityAccountLabel(defaultAccount) : m.mobile_antigravity_default_account(),
                    [m.mobile_antigravity_default_desc(), defaultAccount ? antigravityLoginText(defaultAccount.logado) : ''].filter(Boolean).join(' · '))}
                  {option('new', m.mobile_antigravity_new_account(), m.mobile_antigravity_new_account_desc({ pasta: `~/.antigravity-${wanted || '…'}` }))}
                </View>
                {target === 'new' ? (
                  <SettingsRow title={m.novacred_nome_conta()} description={m.mobile_antigravity_extra_headless_only()}>
                    <TextInput accessibilityLabel={m.novacred_nome_conta()} placeholder={m.mobile_antigravity_name_placeholder()} value={name}
                      onChangeText={setName} autoCapitalize="none" autoCorrect={false} editable={!busy} returnKeyType="go"
                      onSubmitEditing={() => void start()} placeholderTextColor={c.faint}
                      style={[styles.input, { color: c.text, borderColor: c.borderStrong, backgroundColor: c.inset }]} />
                  </SettingsRow>
                ) : null}
              </SectionCard>
              <View style={styles.actions}>
                <Pill label={m.comum_cancelar()} disabled={!!busy} onPress={() => void cancel()} />
                <Pill icon="LogIn" label={m.contas_entrar()} disabled={!!busy || (target === 'new' && !wanted)} onPress={() => void start()} />
              </View>
            </>
          ) : null}

          {busy === 'start' || attempt?.estado === 'iniciando' ? (
            <View style={styles.line}>
              <ActivityIndicator color={c.accent} />
              <Text style={[styles.text, { color: c.text }]} accessibilityLiveRegion="polite">{m.mobile_antigravity_starting()}</Text>
            </View>
          ) : null}

          {waiting ? (
            <SectionCard>
              <SettingsRow title={m.mobile_antigravity_step_link()}>
                {attempt?.link ? <Text selectable numberOfLines={4} style={[styles.link, { color: c.accentText, borderColor: c.border, backgroundColor: c.inset }]}>{attempt?.link}</Text> : null}
                <View style={styles.actions}>
                  <Pill icon="ExternalLink" label={m.contas_login_abrir()} disabled={!attempt?.link} onPress={() => void external(false)} />
                  <Pill icon="Copy" label={copied ? m.mobile_antigravity_copied() : m.contas_login_copiar_link()} disabled={!attempt?.link} onPress={() => void external(true)} />
                </View>
              </SettingsRow>
              <SettingsRow title={m.mobile_antigravity_step_code()}>
                <TextInput accessibilityLabel={m.contas_login_codigo()} placeholder={m.contas_codigo_placeholder()} value={code}
                  onChangeText={setCode} autoCapitalize="none" autoCorrect={false} spellCheck={false} editable={!busy && !sent}
                  returnKeyType="send" onSubmitEditing={() => void submit()} placeholderTextColor={c.faint}
                  style={[styles.input, { color: c.text, borderColor: c.borderStrong, backgroundColor: c.inset }]} />
                <View style={styles.actions}>
                  <Pill icon="ClipboardPaste" label={m.mobile_antigravity_paste()} disabled={!!busy || sent} onPress={() => void paste()} />
                  <Pill label={m.mobile_antigravity_send_code()} disabled={!!busy || sent || !code.trim()} onPress={() => void submit()} />
                </View>
              </SettingsRow>
            </SectionCard>
          ) : null}
          {waiting && (sent || busy === 'code') ? (
            <View style={styles.line}>
              <ActivityIndicator color={c.accent} />
              <Text style={[styles.text, { color: c.text }]} accessibilityLiveRegion="polite">{m.contas_login_confirmando()}</Text>
            </View>
          ) : null}

          {done ? (
            <SectionCard>
              <SettingsRow icon="CircleCheck" title={m.contas_login_conectada()} description={m.contas_login_pronta()} />
            </SectionCard>
          ) : null}
          {failed ? (
            <Text accessibilityRole="alert" style={[styles.text, { color: theme.tokens.status.error }]}>
              {[m.mobile_antigravity_login_failed(), tail].filter(Boolean).join('\n')}
            </Text>
          ) : null}

          {/* Termos só existem na padrão: a adicional não os mostra. */}
          {!done && signing === 'default' ? <Text style={[styles.note, { color: theme.tokens.status.warning }]}>{m.mobile_antigravity_terms_hint()}</Text> : null}
          {error ? <Text accessibilityRole="alert" style={[styles.text, { color: theme.tokens.status.error }]}>{error}</Text> : null}
          {readError ? <Text accessibilityRole="alert" style={[styles.text, { color: theme.tokens.status.error }]}>{readError}</Text> : null}

          {!choosing ? (
            <View style={styles.actions}>
              {done ? <Pill label={m.contas_login_concluir()} onPress={close} />
                : <Pill label={m.comum_cancelar()} disabled={busy === 'cancel'} onPress={() => void cancel()} />}
              {failed || ((error || readError) && !liveNow && !done) ? <Pill label={m.novacred_codex_tentar()} disabled={!!busy} onPress={() => void start()} /> : null}
            </View>
          ) : null}
        </ScrollView>
      </KeyboardAvoidingView>
    </Sheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  fill: { flex: 1 },
  root: { padding: theme.base.space[4], paddingBottom: theme.base.space[8], gap: theme.base.space[3] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  text: { fontSize: theme.base.text.sm },
  note: { fontSize: theme.base.text.xs, lineHeight: 18 },
  line: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  option: { minHeight: 56, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], borderTopWidth: 1,
    paddingVertical: theme.base.space[3], paddingHorizontal: theme.base.space[4] },
  optionTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  optionTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  optionDesc: { fontSize: theme.base.text.xs },
  input: { minHeight: 44, borderWidth: 1, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], fontSize: theme.base.text.sm },
  link: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs, borderWidth: 1, borderRadius: theme.base.radius.md,
    padding: theme.base.space[2] },
}));
