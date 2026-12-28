import { useState } from 'react';
import { Text } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useSettingsColors } from '../config/colors';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Notice, useMachineAction } from '../machines/parts';
import { useConnect } from './connectStore';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

export const validCode = (code: string) => /^\d{6}$/.test(code.trim());

/** Código de 6 dígitos que confirma o e-mail. Reenviar repete a troca com a mesma senha, que é quem manda outro código;
 *  `null`: a conta não tem senha, e a prova é a folha da Apple. */
export function EmailCodeStep({ name, email, password, onDone, onLater }: {
  name: string; email: string; password: string | null; onDone: () => void; onLater: () => void;
}) {
  const c = useSettingsColors();
  const [code, setCode] = useState('');
  const action = useMachineAction();
  const ready = !action.busy && validCode(code);
  const confirm = () => {
    if (!ready) return;
    void action.run(async () => {
      try { await useConnect.getState().confirmEmail(name, code); }
      catch (error) { haptic.error(); throw error; }
      haptic.success();
    }, onDone);
  };
  const resend = () => {
    haptic.selection();
    void action.run(async () => {
      const { changeEmail, addEmailWithApple } = useConnect.getState();
      try {
        if (password !== null) await changeEmail(name, password, email);
        else if (!await addEmailWithApple(email)) return;
      } catch (error) { haptic.error(); throw error; }
      haptic.success();
    }, () => setCode(''));
  };
  return <>
    <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.connect_email_code_title()}</Text>
    <MachineHelp>{m.connect_email_code_hint({ email })}</MachineHelp>
    <MachineGroup>
      <MachineField label={m.connect_email_code()} value={code} onChangeText={setCode} editable={!action.busy} keyboardType="number-pad"
        textContentType="oneTimeCode" autoComplete="one-time-code" maxLength={6} returnKeyType="go" onSubmitEditing={confirm} stacked />
    </MachineGroup>
    <Notice text={action.error} error />
    <MachineGroup>
      <MachineRow title={action.busy ? m.mobile_machines_busy() : m.comum_confirmar()} action disabled={!ready} onPress={confirm} />
      <MachineRow title={m.connect_email_resend()} disabled={action.busy} onPress={resend} />
      <MachineRow title={m.connect_email_later()} disabled={action.busy} onPress={onLater} />
    </MachineGroup>
  </>;
}

const styles = StyleSheet.create((theme) => ({
  title: { ...theme.type.heading },
}));
