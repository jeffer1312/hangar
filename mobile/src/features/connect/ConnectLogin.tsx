import { useState } from 'react';
import { useRouter } from 'expo-router';
import { normalizeGuestUser, type Server } from '@hangar/core';
import { AccountEntry } from '../login/AccountEntry';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Notice, useMachineAction } from '../machines/parts';
import { keptClear, keptKey, useKept, useKeptPage } from '../config/keptState';
import { looksLikeEmail, useConnect, type ConnectAccount } from './connectStore';
import { ConnectHero } from './ConnectHero';
import { EmailCodeStep } from './EmailCodeStep';
import { PasswordReset, forgetResetDraft } from './PasswordReset';
import { GuestPicker } from '../login/GuestPicker';
import { useServers } from '../../stores/servers';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

const forgetLoginDraft = () => keptClear(keptKey('connect-login', '', ''));
/** Esquece nome e e-mail digitados no login e na recuperação. */
const forgetDrafts = () => { forgetLoginDraft(); forgetResetDraft(); };
// Na hora em que a conta abre, e não no fim do pedido que a abriu: até lá a pessoa pode ter saído dela e começado
// outro formulário, que não pode ser apagado.
useConnect.subscribe((s, prev) => { if (s.account && !prev.account) forgetLoginDraft(); });

// A senha fica só na memória desta etapa: reenviar o código é trocar o e-mail, que pede a senha.
type Created = { account: ConnectAccount; email: string; password: string };

type Mode = 'entry' | 'create' | 'login' | 'reset' | null;

export function ConnectLogin({ initialMode = null }: { initialMode?: 'create' | 'login' | null }) {
  // `null` é a abertura; `entry`, o Google e o código por e-mail; `login`, a senha.
  const [mode, setMode] = useState<Mode>(initialMode);
  const [reason, setReason] = useState('');
  // Nome e e-mail digitados voltam com a tela; a senha não.
  const k = useKeptPage('connect-login', '');
  const [name, setName] = useKept(k('name'), '');
  const [email, setEmail] = useKept(k('email'), '');
  const [password, setPassword] = useState('');
  const [created, setCreated] = useState<Created | null>(null);
  const [guest, setGuest] = useState<{ user: string; servers: Server[] } | null>(null);
  const router = useRouter();
  // O erro é do modo em que foi pedido: trocar entre entrar e criar conta começa limpo.
  const [round, setRound] = useState(0);
  const [sentIn, setSentIn] = useState(-1);
  // Por que a pessoa voltou ao login (sessão encerrada, cofre): aparece na abertura e no formulário.
  const notice = useConnect((s) => s.notice);
  const action = useMachineAction();
  const creating = mode === 'create';
  const ready = !action.busy && !!name.trim() && !!password && (!creating || looksLikeEmail(email));
  const choose = (next: Mode) => { setMode(next); setReason(''); setRound(round + 1); };
  const submit = () => {
    if (!ready) return;
    setSentIn(round);
    // A senha só sai do campo quando a conta abriu: errada, a pessoa corrige em vez de redigitar.
    void action.run(async () => {
      let account: ConnectAccount | null = null;
      try {
        if (creating) account = await useConnect.getState().signUp(name, password, email);
        else {
          // Como na tela inicial: nome de convidada (com "." ou "@") entra nas máquinas dela, não numa conta.
          const found = await useConnect.getState().signInAnywhere(name, password);
          if (found.kind === 'guest') setGuest({ user: normalizeGuestUser(name), servers: found.servers });
        }
      }
      catch (error) { haptic.error(); throw error; }
      haptic.success();
      return account;
    }, (account) => {
      if (account) setCreated({ account, email: email.trim(), password });
      setPassword('');
    });
  };
  // Confirmado ou adiado, a conta abre como no login.
  const openCreated = () => {
    if (created) void action.run(() => useConnect.getState().adoptAccount(created.account), () => setCreated(null));
  };
  if (created) return <>
    <EmailCodeStep name={created.account.name} email={created.email} password={created.password} onDone={openCreated} onLater={openCreated} />
    <Notice text={action.error} error />
  </>;
  if (guest) return <GuestPicker user={guest.user} servers={guest.servers} onLeave={() => setGuest(null)} onEnter={(picked) => {
    useServers.getState().appendImported(picked);
    forgetDrafts();
    haptic.success();
    router.replace('/');
  }} />;
  if (!mode) return <ConnectHero notice={notice} onCreate={() => choose('entry')} onLogin={() => choose('entry')} />;
  if (mode === 'entry') return <AccountEntry notice={notice} onPassword={(login, why) => {
    if (login) setName(login);
    choose('login');
    setReason(why);
  }}>
    <MachineGroup>
      <MachineRow title={m.login_with_password()} onPress={() => choose('login')} />
      <MachineRow title={m.connect_create_free()} onPress={() => choose('create')} />
    </MachineGroup>
  </AccountEntry>;
  if (mode === 'reset') return <PasswordReset initialLogin={name} onBack={() => choose('login')} onDone={() => {}} />;
  const label = creating ? m.connect_sign_up() : m.login_entrar();
  return <>
    <Notice text={notice} error />
    <MachineHelp>{m.connect_login_help()}</MachineHelp>
    <MachineGroup>
      <MachineField label={creating ? m.connect_account_name() : m.login_account_or_user()}
        placeholder={creating ? undefined : m.login_account_or_user_hint()} value={name} onChangeText={setName} editable={!action.busy}
        textContentType="username" autoComplete="username" returnKeyType="next" stacked />
      {creating ? <MachineField label={m.connect_email()} value={email} onChangeText={setEmail} editable={!action.busy} keyboardType="email-address"
        textContentType="emailAddress" autoComplete="email" returnKeyType="next" stacked /> : null}
      <MachineField label={m.login_senha()} value={password} onChangeText={setPassword} editable={!action.busy} secureTextEntry
        textContentType={creating ? 'newPassword' : 'password'} autoComplete={creating ? 'new-password' : 'current-password'}
        returnKeyType="go" onSubmitEditing={submit} stacked />
    </MachineGroup>
    {creating ? <MachineHelp>{m.connect_account_rules()}</MachineHelp> : null}
    <Notice text={sentIn === round ? action.error : reason} error />
    <MachineGroup>
      <MachineRow title={action.busy ? m.mobile_machines_busy() : label} action disabled={!ready} onPress={submit} />
      {creating ? null : <MachineRow title={m.connect_forgot_password()} disabled={action.busy} onPress={() => { setPassword(''); choose('reset'); }} />}
      <MachineRow title={creating ? m.connect_have_account() : m.connect_no_account()} disabled={action.busy}
        onPress={() => choose(creating ? 'login' : 'create')} />
      {/* Voltar não deixa a senha esperando no campo escondido. */}
      <MachineRow title={m.comum_voltar()} disabled={action.busy} onPress={() => { setPassword(''); choose('entry'); }} />
    </MachineGroup>
  </>;
}
