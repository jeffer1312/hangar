import { useRef, useState, type ReactNode } from 'react';
import { Platform, Pressable, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { superficie } from '../../theme/superficie';
import { useSettingsColors } from '../config/colors';
import { looksLikeEmail, useConnect } from '../connect/connectStore';
import { useAppleLogin } from '../connect/appleLogin';
import { GoogleMark } from '../connect/GoogleMark';
import { useGoogleWaiting } from '../connect/useGoogleWaiting';
import { useMachineAction } from '../machines/parts';
import { LoginSubmit } from './LoginFields';
import { LoginHeader } from './LoginHeader';
import { messageStyles } from './messageStyles';
import * as m from '@hangar/core/src/paraglide/messages';

const CODE_LENGTH = 6;
const BUTTON_HEIGHT = 52;

/** Entrada pela Apple, pelo Google ou pelo código do e-mail. `children`: as outras formas de entrar.
 *  `onPassword`: o convidado, ou o serviço sem estas entradas, segue pela senha, com o motivo quando há. */
export function AccountEntry({ notice, children, onPassword }: {
  notice: string; children: ReactNode; onPassword: (email: string, reason: string) => void;
}) {
  const { theme, rt } = useUnistyles();
  // No iPhone a loja exige a Apple ao lado do Google: binário sem ela mostra só o e-mail.
  const apple = useAppleLogin();
  const [email, setEmail] = useState('');
  const [focused, setFocused] = useState(false);
  const [others, setOthers] = useState(false);
  const [sent, setSent] = useState<{ email: string; requestId: string } | null>(null);
  const waiting = useGoogleWaiting();
  const action = useMachineAction();
  const ready = !action.busy && looksLikeEmail(email);
  const send = () => {
    if (!ready) return;
    const to = email.trim();
    haptic.selection();
    void action.run(async () => {
      try { return await useConnect.getState().sendLoginCode(to); }
      catch (error) { haptic.error(); throw error; }
    }, (result) => {
      if (result.kind === 'sent') setSent({ email: to, requestId: result.requestId });
      else onPassword(to, result.kind === 'guest' ? m.login_guest_needs_password() : '');
    });
  };
  const google = () => {
    haptic.selection();
    void action.run(async () => {
      try { return await useConnect.getState().startGoogle(); }
      catch (error) { haptic.error(); throw error; }
    }, (started) => { if (!started) onPassword(email.trim(), ''); });
  };
  const signInApple = () => {
    haptic.selection();
    void action.run(async () => {
      try {
        const result = await useConnect.getState().signInApple();
        if (result.kind !== 'taken') return;
        if (result.email) setEmail(result.email);
        throw new Error(m.login_apple_email_taken());
      } catch (error) { haptic.error(); throw error; }
    }, () => {});
  };
  if (sent) return <CodeEntry sent={sent} onResent={(requestId) => setSent({ ...sent, requestId })} onBack={() => setSent(null)} />;
  return <View style={styles.page}>
    <LoginHeader />
    {notice ? <Text accessibilityRole="alert" style={[messageStyles.errorText, styles.center]}>{notice}</Text> : null}
    <View style={styles.form}>
      {/* O botão oficial não tem estado desligado: ocupado, ele só deixa de receber o toque. */}
      {apple ? <View pointerEvents={action.busy ? 'none' : 'auto'} style={action.busy && styles.dim}>
        <apple.AppleAuthenticationButton onPress={signInApple} cornerRadius={theme.base.radius.md} style={{ height: BUTTON_HEIGHT }}
          buttonType={apple.AppleAuthenticationButtonType.SIGN_IN}
          buttonStyle={rt.themeName === 'light' ? apple.AppleAuthenticationButtonStyle.BLACK : apple.AppleAuthenticationButtonStyle.WHITE} />
      </View> : null}
      {Platform.OS === 'android' || apple ? <>
        <Pressable accessibilityRole="button" accessibilityLabel={m.login_google()} accessibilityState={{ disabled: action.busy }} disabled={action.busy} onPress={google}
          style={({ pressed }) => [styles.google, (pressed || action.busy) && styles.dim]}>
          <GoogleMark />
          <Text style={styles.googleText}>{m.login_google()}</Text>
        </Pressable>
        {waiting ? <Text accessibilityLiveRegion="polite" style={messageStyles.waitText}>{m.login_google_waiting()}</Text> : null}
        <View style={styles.or}>
          <View style={styles.line} /><Text style={styles.orText}>{m.login_or()}</Text><View style={styles.line} />
        </View>
      </> : null}
      <TextInput value={email} onChangeText={setEmail} editable={!action.busy} accessibilityLabel={m.login_your_email()} placeholder={m.login_your_email()}
        placeholderTextColor={theme.tokens.text.muted} autoCapitalize="none" autoCorrect={false} spellCheck={false} keyboardType="email-address"
        textContentType="emailAddress" autoComplete="email" returnKeyType="go" onSubmitEditing={send}
        onFocus={() => setFocused(true)} onBlur={() => setFocused(false)} style={[styles.input, focused && styles.inputFocused]} />
      {action.error ? <Text accessibilityRole="alert" style={messageStyles.errorText}>{action.error}</Text> : null}
      <LoginSubmit label={m.login_continue()} text={action.busy ? m.mobile_machines_busy() : m.login_continue()} blocked={!ready} onPress={send} />
    </View>
    <View style={styles.others}>
      <Pressable accessibilityRole="button" accessibilityLabel={m.login_other_ways()} accessibilityState={{ expanded: others }}
        style={styles.link} onPress={() => setOthers(!others)}>
        <Text style={styles.linkText}>{m.login_other_ways()}</Text>
        {others ? <Icon name="ChevronDown" size={16} color={theme.tokens.text.muted} /> : null}
      </Pressable>
      {others ? children : null}
    </View>
  </View>;
}

function CodeEntry({ sent, onResent, onBack }: {
  sent: { email: string; requestId: string }; onResent: (requestId: string) => void; onBack: () => void;
}) {
  const c = useSettingsColors();
  const [code, setCode] = useState('');
  const input = useRef<TextInput>(null);
  const action = useMachineAction();
  // O último dígito já entra: não há botão de confirmar.
  const change = (text: string) => {
    if (action.busy) return;
    const digits = text.replace(/\D/g, '').slice(0, CODE_LENGTH);
    setCode(digits);
    if (digits.length < CODE_LENGTH) return;
    void action.run(async () => {
      try { await useConnect.getState().confirmLoginCode(sent.requestId, sent.email, digits); }
      catch (error) { haptic.error(); setCode(''); throw error; }
      haptic.success();
    }, () => {});
  };
  const resend = () => {
    haptic.selection();
    void action.run(async () => {
      try {
        const result = await useConnect.getState().sendLoginCode(sent.email);
        // Quem já recebeu um código não virou convidado: só um serviço trocado no meio chega aqui.
        if (result.kind !== 'sent') throw new Error(m.connect_error_unavailable());
        return result.requestId;
      } catch (error) { haptic.error(); throw error; }
    }, (requestId) => { onResent(requestId); setCode(''); input.current?.focus(); });
  };
  return <View style={styles.page}>
    <LoginHeader title={m.login_code_title()} subtitle={m.login_code_sent({ email: sent.email })} />
    <View style={styles.form}>
      <View>
        <View style={styles.boxes} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
          {Array.from({ length: CODE_LENGTH }, (_, i) => <View key={i} style={[styles.box, i === Math.min(code.length, CODE_LENGTH - 1) && styles.inputFocused]}>
            <Text style={[styles.digit, { color: c.text }]} maxFontSizeMultiplier={1.2}>{code[i] ?? ''}</Text>
          </View>)}
        </View>
        {/* Um campo só por cima das caixas: o código colado ou sugerido pelo teclado entra inteiro. Transparente na cor, e
            não na opacidade: com ela em zero o iOS não o toca nem o lê. */}
        <TextInput ref={input} value={code} onChangeText={change} autoFocus caretHidden accessibilityLabel={m.connect_email_code()}
          keyboardType="number-pad" textContentType="oneTimeCode" autoComplete="one-time-code" maxLength={CODE_LENGTH} style={styles.codeInput} />
      </View>
      {action.busy ? <Text accessibilityLiveRegion="polite" style={messageStyles.waitText}>{m.login_entrando()}</Text> : null}
      {action.error ? <Text accessibilityRole="alert" style={[messageStyles.errorText, styles.center]}>{action.error}</Text> : null}
    </View>
    <View>
      <Link label={m.connect_email_resend()} disabled={action.busy} onPress={resend} />
      <Link label={m.login_other_email()} disabled={action.busy} onPress={onBack} />
    </View>
  </View>;
}

function Link({ label, disabled, onPress }: { label: string; disabled: boolean; onPress: () => void }) {
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled }} disabled={disabled} style={styles.link} onPress={onPress}>
    <Text style={styles.linkText}>{label}</Text>
  </Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  page: { gap: theme.base.space[6] },
  form: { gap: theme.base.space[3] },
  center: { textAlign: 'center' },
  google: { minHeight: BUTTON_HEIGHT, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[3],
    borderRadius: theme.base.radius.md, backgroundColor: theme.tokens.text.primary },
  googleText: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.bg.base },
  dim: { opacity: 0.7 },
  or: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  line: { flex: 1, height: 1, backgroundColor: theme.tokens.border.default },
  orText: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  input: { height: 52, borderWidth: 1, borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.md, backgroundColor: superficie(theme, 0.8),
    color: theme.tokens.text.primary, fontSize: theme.base.text.base, paddingHorizontal: theme.base.space[4] },
  inputFocused: { borderColor: theme.tokens.accent.base },
  boxes: { flexDirection: 'row', justifyContent: 'center', gap: theme.base.space[2] },
  box: { flex: 1, maxWidth: 48, height: 60, alignItems: 'center', justifyContent: 'center', borderWidth: 1, borderColor: theme.tokens.border.default,
    borderRadius: theme.base.radius.md, backgroundColor: superficie(theme, 0.8) },
  digit: { ...theme.type.title },
  codeInput: { position: 'absolute', top: 0, right: 0, bottom: 0, left: 0, color: 'transparent' },
  others: { gap: theme.base.space[2] },
  link: { minHeight: 44, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[1.5] },
  linkText: { ...theme.type.label, color: theme.tokens.text.muted },
}));
