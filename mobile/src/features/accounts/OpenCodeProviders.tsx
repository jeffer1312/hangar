import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, Switch, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import * as Linking from 'expo-linking';
import { canConnectOpenCode, cancelOpenCodeLogin, connectOpenCodeKey, finishOpenCodeLogin, getOpenCodeLogin, getOpenCodeProviders, groupOpenCodeProviders,
  openCodeAnswer, openCodeFields, openCodeNeedsForm, startOpenCodeLogin, type OpenCodeAnswers, type OpenCodeConnection, type OpenCodeField, type OpenCodeLogin,
  type OpenCodeMethod, type OpenCodeProvider, type OpenCodeProviders, type Server } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { SettingsList } from '../../ui/SettingsList';
import { haptic } from '../../ui/haptics';
import { Pill } from '../config/PageHeader';
import { SettingsRow } from '../config/SettingsRow';
import { useSettingsColors } from '../config/colors';
import { Field, MachineSheet, Notice } from '../machines/parts';
import type { AccountRowData } from './AccountRow';
import { AccountSearch } from './AccountsToolbar';
import * as m from '@hangar/core/src/paraglide/messages';

const POLL_MS = 1000;
const fail = (e: unknown) => e instanceof Error ? e.message : m.erro_desconhecido();

/** O logo que o app já tem para o provedor. */
export function openCodeGlyph(id: string): AccountRowData['provider'] {
  if (id.startsWith('opencode')) return 'opencode';
  if (id === 'openai') return 'codex';
  if (id === 'anthropic') return 'claude';
  return id.includes('kimi') ? 'kimi' : '';
}

export function openCodeVia(connection: OpenCodeConnection): string {
  switch (connection.type) {
    case 'key': return m.opencode_providers_via_key();
    case 'env': return m.opencode_providers_via_env({ name: connection.label });
    case 'external': return m.opencode_providers_via_external();
    default: return m.opencode_providers_via_oauth();
  }
}

/** `connection`: a que troca de chave ou entra de novo; sem ela, o provedor ganha mais uma. */
export type OpenCodeTarget = { provider?: string; connection?: OpenCodeConnection };

type LiveLogin = Extract<OpenCodeLogin, { done: false }>;
type Step = { at: 'list' } | { at: 'methods'; provider: OpenCodeProvider } | { at: 'form'; provider: OpenCodeProvider; method: OpenCodeMethod }
  | { at: 'login'; provider: OpenCodeProvider; method: OpenCodeMethod; login: LiveLogin };

export function OpenCodeProviderSheet({ server, target, onChanged, onClose, onOpenAgents }: {
  server: Server; target: OpenCodeTarget; onChanged: (warning?: string) => void; onClose: () => void; onOpenAgents: () => void;
}) {
  const c = useSettingsColors();
  const [data, setData] = useState<OpenCodeProviders | null>(null);
  const [step, setStep] = useState<Step>({ at: 'list' });
  const [term, setTerm] = useState('');
  const [key, setKey] = useState('');
  const [typed, setTyped] = useState<OpenCodeAnswers>({});
  const [code, setCode] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [readError, setReadError] = useState('');
  const [output, setOutput] = useState('');
  const live = useRef<{ provider: string; login: LiveLogin } | null>(null);
  // Muda a cada login começado, abandonado ou terminado: a resposta de um anterior não vale mais.
  const turn = useRef(0);

  // A tentativa largada também vence sozinha no OpenCode: a falha ao cancelar não muda nada para a pessoa.
  const cancel = (provider: string, login: LiveLogin) => { void cancelOpenCodeLogin(server, provider, login.kind, login.attempt).catch(() => {}); };
  const abandon = () => {
    turn.current++;
    if (live.current) cancel(live.current.provider, live.current.login);
    live.current = null;
  };
  const done = (warning?: string) => {
    turn.current++; live.current = null;
    if (warning) haptic.error(); else haptic.success();
    onChanged(warning); onClose();
  };

  const go = (next: Step) => { setError(''); setReadError(''); setOutput(''); setCode(''); setStep(next); };

  /** Um pedido por vez; a resposta que chega depois de a pessoa sair do passo não mexe na tela. */
  const run = async (work: (mine: () => boolean) => Promise<void>) => {
    const now = turn.current;
    const mine = () => now === turn.current;
    setBusy(true); setError('');
    try {
      await work(mine);
    } catch (e) {
      if (mine()) { setError(fail(e)); haptic.error(); }
    } finally {
      if (mine()) setBusy(false);
    }
  };

  const begin = (provider: OpenCodeProvider, method: OpenCodeMethod, answer: Record<string, string | number | boolean>) => {
    abandon();
    return run(async (mine) => {
      const login = await startOpenCodeLogin(server, provider.id, { method: method.id ?? '', answer });
      if (!mine()) { if (!login.done) cancel(provider.id, login); return; }
      if (login.done) { done(); return; }
      live.current = { provider: provider.id, login };
      go({ at: 'login', provider, method, login });
      if (login.url) await Linking.openURL(login.url);
    });
  };

  const pick = (provider: OpenCodeProvider, method: OpenCodeMethod) => {
    setKey(''); setTyped({});
    if (openCodeNeedsForm(method)) { go({ at: 'form', provider, method }); return; }
    // É aqui que a recusa do login aparece, com o botão para tentar de novo.
    go({ at: 'methods', provider });
    const defaults = openCodeAnswer(method.fields, {});
    void begin(provider, method, 'answer' in defaults ? defaults.answer : {});
  };
  const open = (provider: OpenCodeProvider) => {
    if (provider.methods.length === 1) pick(provider, provider.methods[0]);
    else go({ at: 'methods', provider });
  };

  const load = async () => {
    const mine = turn.current;
    setError('');
    try {
      const next = await getOpenCodeProviders(server, true);
      if (mine !== turn.current) return;
      setData(next);
      const provider = next.providers.find((one) => one.id === target.provider);
      if (!provider) return;
      const byKey = target.connection?.type === 'key' ? provider.methods.find((one) => one.type === 'key') : undefined;
      if (byKey) pick(provider, byKey); else open(provider);
    } catch (e) {
      if (mine === turn.current) setError(fail(e));
    }
  };

  useEffect(() => {
    void load();
    return abandon;
    // eslint-disable-next-line react-hooks/exhaustive-deps -- uma vez por folha; a tela a remonta por servidor
  }, []);

  const attempt = step.at === 'login' ? step.login.attempt : null;
  useEffect(() => {
    if (step.at !== 'login') return;
    const mine = turn.current;
    let timer: ReturnType<typeof setTimeout>;
    const read = async () => {
      try {
        const now = await getOpenCodeLogin(server, step.provider.id, step.login.kind, step.login.attempt);
        if (mine !== turn.current) return;
        if (now.status === 'complete') { done(); return; }
        if (now.status !== 'pending') {
          turn.current++; live.current = null;
          setBusy(false); haptic.error();
          go(openCodeNeedsForm(step.method) ? { at: 'form', provider: step.provider, method: step.method } : { at: 'methods', provider: step.provider });
          setError(now.status === 'expired' ? m.opencode_providers_login_expired() : [m.opencode_providers_login_failed(), now.message].filter(Boolean).join('\n'));
          return;
        }
        setReadError('');
        setOutput(now.message ?? '');
        timer = setTimeout(() => void read(), POLL_MS);
      } catch (e) {
        if (mine !== turn.current) return;
        // O login pode estar terminando no navegador: a leitura insiste, com o motivo à vista.
        setReadError(fail(e));
        timer = setTimeout(() => void read(), POLL_MS * 3);
      }
    };
    timer = setTimeout(() => void read(), POLL_MS);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- uma leitura por tentativa
  }, [attempt]);

  const submit = async (provider: OpenCodeProvider, method: OpenCodeMethod) => {
    if (busy) return;
    const result = openCodeAnswer(method.fields, typed);
    if ('missing' in result) {
      const field = result.missing.title ?? result.missing.key;
      setError(result.missing.type === 'external' ? m.opencode_providers_link_missing({ field }) : m.opencode_providers_field_missing({ field }));
      haptic.error();
      return;
    }
    if (method.type !== 'key') { await begin(provider, method, result.answer); return; }
    if (!key.trim()) { setError(m.opencode_providers_field_missing({ field: m.opencode_providers_key_label() })); haptic.error(); return; }
    await run(async (mine) => {
      try {
        await connectOpenCodeKey(server, provider.id, { key: key.trim(), answer: result.answer,
          replace: provider.id === target.provider ? target.connection?.id ?? undefined : undefined });
      } catch (e) {
        // A nova entrou e só a antiga não saiu: tentar de novo criaria outra.
        if (mine() && (e as { code?: string } | null)?.code === 'opencode_old_key_kept') { done(fail(e)); return; }
        // Com a folha fechada, quem mostra a recusa é a tela de Contas.
        onChanged(mine() ? undefined : fail(e));
        throw e;
      }
      if (mine()) done(); else onChanged();
    });
  };

  const sendCode = async (provider: OpenCodeProvider, login: LiveLogin) => {
    if (busy || !code.trim()) return;
    await run(async (mine) => {
      await finishOpenCodeLogin(server, provider.id, login.kind, login.attempt, code.trim());
      if (mine()) setCode('');
    });
  };

  const back = () => {
    abandon(); setBusy(false);
    // Folha aberta numa conta da lista volta para a lista de contas, não para a de provedores.
    if (step.at === 'login' || (step.at === 'form' && step.provider.methods.length > 1 && !target.connection)) go({ at: 'methods', provider: step.provider });
    else if (target.provider) onClose();
    else go({ at: 'list' });
  };

  const title = step.at === 'list' ? m.opencode_providers_add() : m.opencode_providers_connect_title({ name: step.provider.name });
  return (
    <MachineSheet title={title} onClose={onClose}>
      {step.at === 'list' && data?.installed ? <ProviderList list={data.providers} term={term} onTerm={setTerm} onConnect={open} /> : null}
      {step.at === 'list' && data && !data.installed ? <>
        <Text style={[styles.text, { color: c.muted }]}>{m.opencode_providers_missing()}</Text>
        <View style={styles.actions}><Pill label={m.opencode_providers_open_agents()} onPress={onOpenAgents} /></View>
      </> : null}
      {!data && !error ? <Waiting text={m.opencode_providers_loading()} /> : null}

      {step.at === 'methods' ? <View>{step.provider.methods.map((method) => (
        <SettingsRow key={`${method.type}:${method.id ?? ''}`} title={method.type === 'key' ? m.opencode_providers_key_label() : method.label ?? m.opencode_providers_sign_in()}
          right={<Pill label={method.type === 'key' ? m.opencode_providers_use_key() : m.opencode_providers_sign_in()} disabled={busy}
            onPress={() => pick(step.provider, method)} />} />
      ))}</View> : null}

      {step.at === 'form' ? <>
        {step.method.type === 'key' ? <>
          <Field label={m.opencode_providers_key_label()} value={key} onChangeText={setKey} secureTextEntry editable={!busy} autoComplete="off" spellCheck={false} />
          <Text style={[styles.note, { color: c.muted }]}>{m.opencode_providers_key_stored()}</Text>
        </> : null}
        {openCodeFields(step.method.fields, typed).filter((field) => !field.hidden).map((field) => (
          <FormField key={field.key} field={field} value={typed[field.key]} disabled={busy} onChange={(value) => setTyped((now) => ({ ...now, [field.key]: value }))} />
        ))}
      </> : null}

      {step.at === 'login' ? <LoginStep login={step.login} output={output} code={code} onCode={setCode} busy={busy} onSend={() => void sendCode(step.provider, step.login)}
        onOpen={(url) => void Linking.openURL(url).catch((e: unknown) => setError(fail(e)))} /> : null}

      <Notice text={error || readError} error />
      {!data && error ? <View style={styles.actions}><Pill label={m.lista_tentar_novamente()} onPress={() => void load()} /></View> : null}
      {step.at !== 'list' ? <View style={styles.actions}>
        <Pill label={step.at === 'login' ? m.comum_cancelar() : m.comum_voltar()} onPress={back} disabled={busy && step.at === 'form' && step.method.type === 'key'} />
        {step.at === 'form' ? <Pill label={step.method.type === 'key' ? m.opencode_providers_connect() : m.opencode_providers_sign_in()} disabled={busy}
          onPress={() => void submit(step.provider, step.method)} /> : null}
      </View> : null}
      {busy && step.at !== 'login' ? <ActivityIndicator color={c.accent} /> : null}
    </MachineSheet>
  );
}

function Waiting({ text }: { text: string }) {
  const c = useSettingsColors();
  return <View style={styles.line}>
    <ActivityIndicator color={c.accent} />
    <Text style={[styles.text, styles.grow, { color: c.text }]} accessibilityLiveRegion="polite">{text}</Text>
  </View>;
}

function ProviderList({ list, term, onTerm, onConnect }: {
  list: OpenCodeProvider[]; term: string; onTerm: (term: string) => void; onConnect: (provider: OpenCodeProvider) => void;
}) {
  const c = useSettingsColors();
  const { connected, popular, rest } = groupOpenCodeProviders(list, term);
  const group = (title: string, part: OpenCodeProvider[]) => part.length ? <View key={title}>
    <Text accessibilityRole="header" style={[styles.group, { color: c.muted }]}>{title}</Text>
    {part.map((one) => <View key={one.id} style={[styles.provider, { borderTopColor: c.border }]}>
      <ProviderMark id={one.id} name={one.name} />
      <View style={styles.grow}>
        <Text style={[styles.title, { color: c.text }]} numberOfLines={2}>{one.name}</Text>
        {one.connections.length ? <Text style={[styles.note, { color: c.muted }]} numberOfLines={1}>{one.connections.map(openCodeVia).join(' · ')}</Text> : null}
      </View>
      {canConnectOpenCode(one) ? <Pressable onPress={() => onConnect(one)} accessibilityRole="button" accessibilityLabel={m.opencode_providers_connect_title({ name: one.name })}
          style={({ pressed }) => [styles.connect, { borderColor: c.borderStrong }, pressed && { backgroundColor: c.hover }]}>
          <Icon name="Plus" size={14} color={c.text} />
          <Text style={[styles.connectText, { color: c.text }]}>{m.opencode_providers_connect()}</Text>
        </Pressable> : null}
    </View>)}
  </View> : null;
  return <>
    <AccountSearch value={term} onChange={onTerm} label={m.opencode_providers_search()} />
    {group(m.opencode_providers_connected(), connected)}
    {group(m.opencode_providers_popular(), popular)}
    {group(m.opencode_providers_all(), rest)}
    {term.trim() && !connected.length && !popular.length && !rest.length
      ? <Text style={[styles.text, { color: c.muted }]}>{m.opencode_providers_search_empty({ term: term.trim() })}</Text> : null}
  </>;
}

function ProviderMark({ id, name }: { id: string; name: string }) {
  const c = useSettingsColors();
  const glyph = openCodeGlyph(id);
  if (glyph) return <ProviderGlyph provider={glyph} size={MARK} />;
  return <View style={[styles.mark, { backgroundColor: c.hover }]} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <Text style={[styles.markText, { color: c.muted }]} maxFontSizeMultiplier={1}>{name.replace(/[^\p{L}\p{N}]/gu, '').slice(0, 2).toUpperCase()}</Text>
  </View>;
}

function FormField({ field, value, disabled, onChange }: {
  field: OpenCodeField; value: string | number | boolean | undefined; disabled: boolean; onChange: (value: string | boolean) => void;
}) {
  const c = useSettingsColors();
  const label = field.title ?? field.key;
  const shown = value ?? field.default;
  const url = field.url;
  if (field.type === 'external') return url && /^https?:\/\//.test(url)
    ? <Pill icon="ExternalLink" label={label} onPress={() => void Linking.openURL(url).then(() => onChange(true), () => haptic.error())} /> : null;
  if (field.type === 'boolean') return <SettingsRow title={label} description={field.description}
    right={<Switch accessibilityLabel={label} value={shown === true} disabled={disabled} onValueChange={onChange} />} />;
  const chosen = String(shown ?? '');
  return <View style={styles.field}>
    {field.options ? <>
      <Text style={[styles.name, { color: c.text }]}>{label}</Text>
      <SettingsList searchable={false} items={field.options.map((one) => ({ id: one.value, label: one.label, hint: one.description, selected: one.value === chosen, disabled }))} onPick={onChange} />
    </> : null}
    {!field.options || field.custom ? <Field label={label} value={chosen} onChangeText={onChange} placeholder={field.placeholder} editable={!disabled} spellCheck={false}
      keyboardType={field.type === 'string' ? 'default' : 'numbers-and-punctuation'} /> : null}
    {field.description ? <Text style={[styles.note, { color: c.muted }]}>{field.description}</Text> : null}
  </View>;
}

/** `output`: o que o programa do provedor escreveu, como o endereço e o código que ele pede. */
function LoginStep({ login, output, code, onCode, busy, onSend, onOpen }: {
  login: LiveLogin; output: string; code: string; onCode: (code: string) => void; busy: boolean; onSend: () => void; onOpen: (url: string) => void;
}) {
  const c = useSettingsColors();
  const url = login.url;
  return <>
    <Text style={[styles.text, { color: c.muted }]}>{url ? m.opencode_providers_login_hint() : m.opencode_providers_command_wait()}</Text>
    {login.instructions ? <Text selectable style={[styles.text, { color: c.text }]}>{login.instructions}</Text> : null}
    {output ? <Text selectable style={[styles.output, { color: c.text, backgroundColor: c.inset }]}>{output}</Text> : null}
    {login.notice ? <Notice text={login.notice} /> : null}
    <Waiting text={m.opencode_providers_login_wait()} />
    {url ? <View style={styles.actions}><Pill icon="ExternalLink" label={m.opencode_providers_open_again()} onPress={() => onOpen(url)} /></View> : null}
    {login.code || login.paste ? <>
      <Field label={login.code ? m.opencode_providers_code() : m.opencode_providers_paste()} placeholder={login.code ? undefined : m.opencode_providers_paste_hint()}
        value={code} onChangeText={onCode} editable={!busy} spellCheck={false} returnKeyType="send" onSubmitEditing={onSend} />
      <View style={styles.actions}><Pill label={login.code ? m.opencode_providers_send_code() : m.opencode_providers_send_address()} disabled={busy || !code.trim()} onPress={onSend} /></View>
    </> : null}
  </>;
}

const MARK = 32;
const styles = StyleSheet.create((theme) => ({
  text: { fontSize: theme.base.text.sm, lineHeight: 20 },
  note: { fontSize: theme.base.text.xs, lineHeight: 18 },
  grow: { flex: 1 },
  line: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  field: { gap: theme.base.space[2] },
  group: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, paddingTop: theme.base.space[3], paddingBottom: theme.base.space[2] },
  provider: { minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], borderTopWidth: 1, paddingVertical: theme.base.space[2] },
  name: { flex: 1, minWidth: 0, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  output: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs, lineHeight: 18, padding: theme.base.space[2], borderRadius: theme.base.radius.md },
  connect: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md },
  connectText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  mark: { width: MARK, height: MARK, borderRadius: theme.base.radius.xs, alignItems: 'center', justifyContent: 'center' },
  markText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
}));
