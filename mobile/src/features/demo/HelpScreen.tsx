import { useMemo, useRef, useState } from 'react';
import { AccessibilityInfo, Keyboard, Platform, Pressable, Text, View } from 'react-native';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { useRouter } from 'expo-router';
import { usePreventRemove } from 'expo-router/react-navigation';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { HELP_QUESTION_MAX, registrarDiag } from '@hangar/core';
import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { onMarkdownLinkPress } from '../../chat/openTextLink';
import { useSettingsColors } from '../config/colors';
import { useKept, useKeptPage } from '../config/keptState';
import { useConnect } from '../connect/connectStore';
import { MachinePage } from '../machines/MachinePage';
import { Notice } from '../machines/parts';
import { prefs } from '../../stores/prefs';
import { superficie } from '../../theme/superficie';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { MultilineInput } from '../../ui/MultilineInput';
import { HELP_ANSWERS } from './helpAnswers';
import { DemoButton } from './parts';
import * as m from '@hangar/core/src/paraglide/messages';

// Aceite próprio: o da conversa descreve o envio ao computador da pessoa, e aqui a pergunta passa pelo serviço do Hangar.
const CONSENT_KEY = 'ai.help.consent.v1';

const SUGGESTIONS = 3;

function readConsent(): boolean {
  try { return prefs.getBoolean(CONSENT_KEY) === true; } catch { return false; /* ilegível: o aviso volta */ }
}
// No Android quem fala é a região viva do próprio texto.
const announce = (text: string) => { if (Platform.OS === 'ios') AccessibilityInfo.announceForAccessibility(text); };

type Turn = { question: string; answer: string | null };
type Problem = { code?: string; text: string };

/** Respostas prontas saem do aparelho; a pergunta digitada pede o aceite e a conta grátis. A conversa vive só enquanto a tela está aberta. */
export function HelpScreen() {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const router = useRouter();
  const signedIn = useConnect((s) => !!s.account);
  // O texto volta depois da ida ao cadastro.
  const k = useKeptPage('help', '');
  const [text, setText] = useKept(k('question'), '');
  const [turns, setTurns] = useState<Turn[]>([]);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [notice, setNotice] = useState(false);
  const [accepted, setAccepted] = useState(readConsent);
  const sending = useRef(false);
  const markdown = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const busy = turns.some((turn) => turn.answer === null);
  const ready = !busy && !!text.trim();
  const left = HELP_ANSWERS.filter((item) => !turns.some((turn) => turn.question === item.question()));

  // O aviso ocupa a mesma rota: voltar fecha só ele, e a conversa continua.
  usePreventRemove(notice, () => setNotice(false));

  const send = async (consented = accepted) => {
    const question = text.trim();
    if (!question || sending.current) return;
    sending.current = true;
    try {
      await useConnect.getState().load();
      if (!consented || !useConnect.getState().account) { Keyboard.dismiss(); setNotice(true); return; }
      const history = turns.flatMap(({ question: asked, answer }) => (answer === null ? []
        : [{ role: 'user' as const, text: asked }, { role: 'assistant' as const, text: answer }]));
      setProblem(null); setText('');
      setTurns((all) => [...all, { question, answer: null }]);
      try {
        const answer = await useConnect.getState().askHelp(question, history);
        setTurns((all) => all.map((turn) => (turn.answer === null ? { ...turn, answer } : turn)));
        announce(answer);
      } catch (error) {
        haptic.error();
        setTurns((all) => all.filter((turn) => turn.answer !== null));
        setText((now) => now || question);
        const { code, message } = error as { code?: string; message: string };
        setProblem({ code, text: message });
        announce(message);
      }
    } finally { sending.current = false; }
  };
  const accept = () => {
    setAccepted(true);
    try { prefs.set(CONSENT_KEY, true); } catch (e) {
      registrarDiag({ evento: 'ai_consent.save_failed', nivel: 'aviso', codigo: 'ai_consent_save_failed', detalhe: e instanceof Error ? e.message : String(e) });
    }
    setNotice(false); setProblem(null);
    if (signedIn) void send(true);
    else router.push('/connect?mode=create' as never);
  };

  if (notice) return <MachinePage title={m.help_title()}>
    <View style={[styles.card, { backgroundColor: superficie(theme, 0.8) }]}>
      <Text accessibilityRole="header" style={[styles.heading, { color: c.text }]}>{m.help_notice_title()}</Text>
      <Text style={[styles.small, { color: c.muted }]}>{m.help_notice_third_party()}</Text>
      {signedIn ? null : <Text style={[styles.small, { color: c.muted }]}>{m.help_notice_account()}</Text>}
      <DemoButton kind="primary" label={signedIn ? m.ai_consent_continue() : m.help_notice_create()} onPress={accept} />
      <DemoButton kind="link" label={m.ai_consent_not_now()} onPress={() => setNotice(false)} />
    </View>
  </MachinePage>;

  return <MachinePage title={m.help_title()} followEnd={turns.length || problem ? turns : undefined} bottom={<View style={[styles.composer, { borderColor: c.borderStrong, backgroundColor: superficie(theme, 0.8) }]}>
    <MultilineInput style={styles.input} accessibilityLabel={m.help_placeholder()} placeholder={m.help_placeholder()} value={text} onChangeText={setText}
      editable={!busy} maxLength={HELP_QUESTION_MAX} />
    <Pressable accessibilityRole="button" accessibilityLabel={m.pergunta_enviar()} accessibilityState={{ disabled: !ready, busy }} disabled={!ready}
      onPress={() => { haptic.selection(); void send(); }} style={[styles.send, { backgroundColor: ready ? theme.tokens.accent.base : c.inset }]}>
      <Icon name="ArrowUp" size={18} color={ready ? theme.ink.onAccent : theme.tokens.text.muted} />
    </Pressable>
  </View>}>
    <View style={styles.chat}>
      <Text style={[styles.scope, { color: c.muted }]}>{m.help_scope()}</Text>
      <Text style={[styles.text, { color: c.text }]}>{m.help_greeting()}</Text>
      {turns.map((turn, index) => <View key={index} style={styles.chat}>
        <View style={styles.mine}><Text style={[styles.text, { color: c.text }]}>{turn.question}</Text></View>
        <View accessibilityLiveRegion="polite">
          {turn.answer === null ? <Text style={[styles.text, { color: c.muted }]}>{m.btw_respondendo()}</Text>
            : <EnrichedMarkdownText markdown={turn.answer} markdownStyle={markdown} flavor="github" onLinkPress={onMarkdownLinkPress} />}
        </View>
      </View>)}
      {problem?.code === 'connect_help_limit' ? <View accessibilityRole="alert" accessibilityLiveRegion="polite" style={[styles.card, { backgroundColor: superficie(theme, 0.8) }]}>
        <Text style={[styles.cardTitle, { color: c.text }]}>{m.help_limit_title()}</Text>
        <Text style={[styles.small, { color: c.muted }]}>{m.help_limit_body()}</Text>
      </View> : <Notice text={problem?.text ?? ''} error />}
      {problem?.code === 'connect_email_unconfirmed' ? <DemoButton label={m.help_email_confirm()} onPress={() => { setProblem(null); router.push('/connect' as never); }} /> : null}
      <View style={styles.suggestions}>
        {left.slice(0, SUGGESTIONS).map((item) => <Pressable key={item.id} accessibilityRole="button" accessibilityLabel={item.question()}
          style={[styles.suggestion, { borderColor: c.borderStrong }]}
          onPress={() => { haptic.selection(); setTurns((all) => [...all, { question: item.question(), answer: item.answer() }]); }}>
          <Text style={[styles.suggestionText, { color: c.text }]}>{item.question()}</Text>
        </Pressable>)}
      </View>
    </View>
  </MachinePage>;
}

const styles = StyleSheet.create((theme) => ({
  chat: { gap: theme.base.space[3] },
  scope: { fontSize: theme.base.text.xs },
  text: { ...theme.type.body },
  mine: { alignSelf: 'flex-end', maxWidth: '82%', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderRadius: theme.base.radius.md,
    backgroundColor: superficie(theme, 0.8) },
  suggestions: { gap: theme.base.space[2] },
  suggestion: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.md },
  suggestionText: { fontSize: theme.base.text.sm },
  card: { gap: theme.base.space[3], padding: theme.base.space[4], borderRadius: theme.base.radius.md },
  heading: { ...theme.type.heading },
  cardTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.sm, lineHeight: 21 },
  composer: { flexDirection: 'row', alignItems: 'flex-end', gap: theme.base.space[2], marginHorizontal: theme.base.space[3], marginBottom: theme.base.space[2],
    padding: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.lg },
  input: { flex: 1, minWidth: 0, minHeight: 44 },
  send: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.full },
}));
