import { useState } from 'react';
import { Text } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useSettingsColors } from '../config/colors';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Notice, useMachineAction } from '../machines/parts';
import { keptClear, keptKey, useKept, useKeptPage } from '../config/keptState';
import { useConnect } from './connectStore';
import { validCode } from './EmailCodeStep';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

/** Esquece o login digitado na recuperação: quem entrou não deixa o nome para a próxima pessoa. */
export const forgetResetDraft = () => keptClear(keptKey('connect-reset', '', ''));
// Some quando a conta abre, não no fim do pedido: até lá a pessoa pode ter saído dela e digitado outro login.
useConnect.subscribe((s, prev) => { if (s.account && !prev.account) forgetResetDraft(); });

/** "Esqueci a senha": pede o código pelo nome ou e-mail e troca a senha com ele; a conta abre como num login. */
export function PasswordReset({ initialLogin, onBack, onDone }: { initialLogin: string; onBack: () => void; onDone: () => void }) {
  const c = useSettingsColors();
  // O login digitado volta com a tela; código e senha nova não.
  const k = useKeptPage('connect-reset', '');
  const [login, setLogin] = useKept(k('login'), initialLogin);
  // Voltar ou concluir de propósito: a próxima abertura parte do nome digitado no login.
  const leave = (next: () => void) => () => { keptClear(k('')); next(); };
  const [sent, setSent] = useState(false);
  const [code, setCode] = useState('');
  const [password, setPassword] = useState('');
  const action = useMachineAction();
  const send = () => {
    if (action.busy || !login.trim()) return;
    haptic.selection();
    void action.run(async () => {
      try { await useConnect.getState().requestReset(login); }
      catch (error) { haptic.error(); throw error; }
    }, () => { setSent(true); setCode(''); });
  };
  const ready = !action.busy && validCode(code) && !!password;
  const confirm = () => {
    if (!ready) return;
    // A senha nova só sai do campo quando a troca deu certo: fora da regra, a pessoa corrige em vez de redigitar.
    void action.run(async () => {
      try { await useConnect.getState().confirmReset(login, code, password); }
      catch (error) { haptic.error(); throw error; }
      haptic.success();
    }, () => { setPassword(''); onDone(); });
  };
  return <>
    <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.connect_reset_title()}</Text>
    <MachineGroup>
      {/* O código vale para o login a que foi enviado: trocar o campo depois mandaria a outro. */}
      <MachineField label={m.connect_reset_login()} value={login} onChangeText={setLogin} editable={!action.busy && !sent} spellCheck={false}
        textContentType="username" autoComplete="username" keyboardType="email-address" returnKeyType="send" onSubmitEditing={send} stacked />
      {sent ? <>
        <MachineField label={m.connect_email_code()} value={code} onChangeText={setCode} editable={!action.busy} keyboardType="number-pad"
          textContentType="oneTimeCode" autoComplete="one-time-code" maxLength={6} returnKeyType="next" stacked />
        <MachineField label={m.connect_reset_new_password()} value={password} onChangeText={setPassword} editable={!action.busy} secureTextEntry
          textContentType="newPassword" autoComplete="new-password" returnKeyType="go" onSubmitEditing={confirm} stacked />
      </> : null}
    </MachineGroup>
    {sent ? <MachineHelp>{`${m.connect_reset_sent()} ${m.connect_password_help()}`}</MachineHelp> : null}
    <Notice text={action.error} error />
    <MachineGroup>
      {sent
        ? <MachineRow title={action.busy ? m.mobile_machines_busy() : m.comum_confirmar()} action disabled={!ready} onPress={confirm} />
        : <MachineRow title={action.busy ? m.mobile_machines_busy() : m.connect_reset_send()} action disabled={action.busy || !login.trim()} onPress={send} />}
      <MachineRow title={m.comum_voltar()} disabled={action.busy} onPress={leave(onBack)} />
    </MachineGroup>
  </>;
}

const styles = StyleSheet.create((theme) => ({
  title: { ...theme.type.heading },
}));
