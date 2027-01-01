import { useEffect, useRef, useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { KeyboardAwareScrollView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { normalizeGuestUser, parseInviteLink, type Server } from '@hangar/core';
import { Screen } from '../../ui/Screen';
import { Sheet } from '../../ui/Sheet';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import { LoginField, LoginSubmit } from './LoginFields';
import { messageStyles } from './messageStyles';
import { QrScanner } from './QrScanner';
import { parsePairing } from './pairing';
import { AddressForm } from './AddressForm';
import { GuestPicker } from './GuestPicker';
import { LoginHeader } from './LoginHeader';
import { AccountEntry } from './AccountEntry';
import { ConnectBoundary } from '../connect/ConnectBoundary';
import { AccountHome } from '../connect/Entered';
import { PasswordReset, forgetResetDraft } from '../connect/PasswordReset';
import { useConnect } from '../connect/connectStore';
import { Notice } from '../machines/parts';
import { InvitePanel } from '../share/InvitePanel';
import { TutorialLink } from '../tutorials/TutorialLink';
import { useServers } from '../../stores/servers';
import { openDemo } from '../demo/openDemo';
import * as m from '@hangar/core/src/paraglide/messages';

type Guest = { user: string; servers: Server[] };

/** "Entre no Hangar": Google ou código por e-mail; senha, convidado, QR, endereço e criar conta em "Outras formas de entrar". */
export function LoginScreen() {
  const router = useRouter();
  const { theme } = useUnistyles();
  const withoutServers = useServers((s) => s.servers.length === 0);
  const signedIn = useConnect((s) => !!s.account);
  const token = useConnect((s) => s.account?.token ?? '');
  const notice = useConnect((s) => s.notice);
  const [name, setName] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  // A conta só aparece depois de entrar nesta tela: quem veio buscar o QR não cai na lista de máquinas.
  const [accountOpen, setAccountOpen] = useState(false);
  const entered = useConnect((s) => !!s.entered);
  const [guest, setGuest] = useState<Guest | null>(null);
  const [mode, setMode] = useState<'entry' | 'password' | 'reset'>('entry');
  const [manual, setManual] = useState<{ base: string; token: string } | null>(null);
  const [scanError, setScanError] = useState('');
  const [scanning, setScanning] = useState(false);
  const [inviteOpen, setInviteOpen] = useState(false);
  const [inviteLink, setInviteLink] = useState('');
  // O estado `busy` só chega no próximo render: dois toques seguidos passariam os dois.
  const inFlight = useRef(false);
  useEffect(() => { void useConnect.getState().load(); }, []);
  // O retorno do Google abre a conta por outra tela, com esta embaixo. Nos outros modos quem abre é quem concluiu.
  useEffect(() => { if (entered && mode === 'entry') setAccountOpen(true); }, [entered, mode]);

  const openPassword = (login = '', reason = '') => {
    if (login) setName(login);
    setError(reason);
    setMode('password');
  };

  const submit = async () => {
    if (inFlight.current || !name.trim() || !password) return;
    inFlight.current = true;
    setBusy(true);
    setError('');
    try {
      // A conta guardada é lida antes: lida depois, a leitura atrasada apagaria a que acabou de abrir.
      await useConnect.getState().load();
      const found = await useConnect.getState().signInAnywhere(name, password);
      haptic.success();
      setPassword('');
      forgetResetDraft();
      if (found.kind === 'guest') setGuest({ user: normalizeGuestUser(name), servers: found.servers });
      else setAccountOpen(true);
    } catch (e) {
      haptic.error();
      setError(e instanceof Error && e.message ? e.message : m.login_falha());
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const enterGuest = (picked: Server[]) => {
    useServers.getState().appendImported(picked);
    haptic.success();
    router.replace('/');
  };

  const handleScan = (texto: string) => {
    const cru = texto.trim();
    setScanning(false);
    setScanError('');
    if (parseInviteLink(cru)) {
      setInviteLink(cru);
      setInviteOpen(true);
      return;
    }
    const p = parsePairing(cru);
    if (!p) {
      setScanError(cru.includes('://') ? m.login_url_token_invalidos() : m.login_qr_sem_url());
      return;
    }
    setManual({ base: p.base, token: p.token });
  };

  const ended = notice === m.connect_session_ended() ? notice : '';
  const body = guest
    ? <GuestPicker user={guest.user} servers={guest.servers} onEnter={enterGuest} onLeave={() => setGuest(null)} />
    : accountOpen && signedIn
      ? <ConnectBoundary resetKey={token}>
        <View style={styles.machines}>
          <Notice text={notice} />
          <AccountHome exit onDone={() => router.replace('/')} onPassword={() => {
            openPassword();
            useConnect.getState().signOut().catch((e: Error) => toast.erro(e.message));
          }} />
        </View>
      </ConnectBoundary>
      : mode === 'reset'
        ? <View style={styles.machines}>
          <PasswordReset initialLogin={name} onBack={() => setMode('password')}
            onDone={() => { setPassword(''); setMode('entry'); setAccountOpen(true); }} />
        </View>
      : mode === 'password' ? <View style={styles.page}>
        <LoginHeader />
        <View style={styles.form}>
          {/* A conta caiu (401) e a tela voltou ao formulário: sem o aviso, parece que ela nunca entrou. */}
          {ended ? <Notice text={ended} /> : null}
          <LoginField label={m.login_account_or_user()} value={name} onChangeText={setName} placeholder={m.login_account_or_user_hint()}
            editable={!busy} spellCheck={false} textContentType="username" autoComplete="username" returnKeyType="next" />
          <LoginField label={m.login_senha()} value={password} onChangeText={setPassword} placeholder="••••••••" editable={!busy}
            secureTextEntry textContentType="password" autoComplete="current-password" returnKeyType="go" onSubmitEditing={() => { void submit(); }} />
          {error ? <View style={messageStyles.errorBox}><Text accessibilityRole="alert" style={messageStyles.errorText}>{error}</Text></View> : null}
          <LoginSubmit label={m.login_entrar()} text={busy ? m.login_entrando() : m.login_entrar()} blocked={busy || !name.trim() || !password}
            onPress={() => { void submit(); }} />
          {/* A senha da convidada é derivada no aparelho, o que leva tempo no celular. */}
          {busy ? <Text accessibilityRole="alert" style={messageStyles.waitText}>{m.mobile_sync_login_wait()}</Text> : null}
          <Pressable accessibilityRole="button" accessibilityLabel={m.connect_forgot_password()} disabled={busy} style={styles.link}
            onPress={() => { haptic.selection(); setError(''); setMode('reset'); }}>
            <Text style={[styles.linkText, { color: theme.tokens.accent.base }]}>{m.connect_forgot_password()}</Text>
          </Pressable>
          {/* Voltar não deixa a senha esperando no campo escondido. */}
          <Pressable accessibilityRole="button" accessibilityLabel={m.comum_voltar()} disabled={busy} style={styles.link}
            onPress={() => { haptic.selection(); setError(''); setPassword(''); setMode('entry'); }}>
            <Text style={[styles.linkText, { color: theme.tokens.text.muted }]}>{m.comum_voltar()}</Text>
          </Pressable>
        </View>
      </View>
      : <AccountEntry notice={ended} onPassword={openPassword}>
        <Other label={m.login_with_password()} onPress={() => openPassword()} />
        <Other label={m.connect_create_free()} onPress={() => router.push('/connect?mode=create' as never)} />
        <Other label={m.login_qr()} onPress={() => setScanning(true)} />
        {scanError ? <Text accessibilityRole="alert" style={messageStyles.errorText}>{scanError}</Text> : null}
        <Other label={m.login_address_token()} expanded={!!manual}
          onPress={() => setManual(manual ? null : { base: '', token: '' })} />
        {manual ? <AddressForm key={`${manual.base}|${manual.token}`} base={manual.base} token={manual.token} /> : null}
        <Other label={m.mobile_share_invite_open()} onPress={() => { setInviteLink(''); setInviteOpen(true); }} />
        {withoutServers ? <Other label={m.mobile_demo_open()} hint={m.mobile_demo_open_hint()} onPress={() => openDemo(router)} /> : null}
        <TutorialLink topic="tutorial-connect" />
      </AccountEntry>;

  return (
    <Screen>
      <KeyboardAwareScrollView contentContainerStyle={styles.container} keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag"
        disableScrollOnKeyboardHide bottomOffset={16}>
        <View style={styles.column}>{body}</View>
      </KeyboardAwareScrollView>

      {/* `scrollable` é o que faz a sheet dar a altura do detent ao conteúdo; sem ele o flex:1 da câmera colapsa numa faixa. */}
      <Sheet open={scanning} sizes={['large']} scrollable onDismiss={() => setScanning(false)}>
        {/* Montado só com a folha aberta: ao montar, o leitor já pede a câmera ao sistema. */}
        {scanning ? <QrScanner onScan={handleScan} onClose={() => setScanning(false)}
          onTypeCode={() => { setScanning(false); setManual({ base: '', token: '' }); }} /> : null}
      </Sheet>
      <Sheet open={inviteOpen} sizes={['auto', 'large']} scrollable onDismiss={() => setInviteOpen(false)}>
        {inviteOpen ? <ScrollView keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" contentContainerStyle={styles.inviteForm}>
          <InvitePanel key={inviteLink} initialLink={inviteLink}
            onAccepted={(server, session) => router.replace(`/s/${encodeURIComponent(server.id)}/${encodeURIComponent(session)}`)} />
          <Other label={m.comum_cancelar()} onPress={() => setInviteOpen(false)} />
        </ScrollView> : null}
      </Sheet>
    </Screen>
  );
}

function Other({ label, hint, onPress, expanded }: { label: string; hint?: string; onPress: () => void; expanded?: boolean }) {
  return <Pressable style={[styles.otherBtn, hint ? styles.demo : null]} onPress={onPress} accessibilityRole="button" accessibilityLabel={label}
    accessibilityHint={hint} accessibilityState={expanded === undefined ? undefined : { expanded }}>
    <Text style={styles.otherText}>{label}</Text>
    {hint ? <Text style={styles.demoHint}>{hint}</Text> : null}
  </Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  container: {
    flexGrow: 1,
    alignItems: 'center',
    paddingTop: theme.base.space[10],
    paddingHorizontal: theme.base.space[6],
    paddingBottom: theme.base.space[6],
  },
  column: { width: '100%', maxWidth: 400 },
  machines: { gap: theme.base.space[4] },
  inviteForm: { padding: theme.base.space[4], gap: theme.base.space[3] },
  page: { gap: theme.base.space[6] },
  form: { gap: theme.base.space[4] },
  link: { minHeight: 44, justifyContent: 'center', alignItems: 'center' },
  linkText: { ...theme.type.control },
  otherBtn: {
    minHeight: 48,
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    borderRadius: theme.base.radius.md,
    justifyContent: 'center',
    alignItems: 'center',
  },
  demo: { marginTop: theme.base.space[2], paddingVertical: theme.base.space[2], borderColor: theme.tokens.accent.base },
  demoHint: { color: theme.tokens.text.muted, fontSize: theme.base.text.xs },
  otherText: { color: theme.tokens.text.secondary, fontSize: theme.base.text.base, fontWeight: theme.base.weight.medium },
}));
