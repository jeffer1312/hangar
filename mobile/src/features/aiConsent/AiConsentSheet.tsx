import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { Linking, Pressable, ScrollView, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Sheet } from '../../ui/Sheet';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { PRIVACY_URL } from '../config/privacy';
import { registrarDiag } from '@hangar/core';
import { answerAiConsent, currentAiConsentRequest, registerAiConsentHost, subscribeAiConsent, type AiConsentRequest } from './aiConsent';
import * as m from '@hangar/core/src/paraglide/messages';

const ITEMS: [IconName, () => string][] = [
  ['MessageSquare', m.ai_consent_what],
  ['Sparkles', m.ai_consent_where],
  ['Mic', m.ai_consent_audio],
];

const declinePending = () => {
  const pending = currentAiConsentRequest();
  if (pending) answerAiConsent(pending, false);
};

// Folha que não aparece nesse tempo não vai aparecer: o envio não fica esperando por ela.
const PRESENT_TIMEOUT_MS = 15_000;

/** Na raiz do app: quem abre é o `ensureAiConsent` do primeiro envio. Fechar pelo gesto é "Agora não". */
export function AiConsentHost() {
  const request = useSyncExternalStore(subscribeAiConsent, currentAiConsentRequest);
  // A folha nasce no primeiro pedido e continua montada para a animação de saída.
  const [shown, setShown] = useState(false);
  // Nova montagem da folha: o `present` de um pedido que chega enquanto a anterior fecha é ignorado.
  const [round, setRound] = useState(0);
  // O pedido para o qual esta folha abriu: fechar sem resposta, mesmo antes de aparecer, o recusa. Um pedido
  // que chega durante a saída da anterior não toma o lugar dele; é a folha remontada que abre para o novo.
  const opened = useRef<AiConsentRequest | null>(null);
  const presentTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const clearPresentTimer = () => {
    if (presentTimer.current) clearTimeout(presentTimer.current);
    presentTimer.current = null;
  };
  // A folha não apareceu: recusa o envio e sai da árvore, para o próximo pedido abrir numa folha nova.
  const giveUp = () => {
    clearPresentTimer();
    opened.current = null;
    declinePending();
    setShown(false);
  };
  const openFor = (next: AiConsentRequest) => {
    opened.current = next;
    clearPresentTimer();
    presentTimer.current = setTimeout(() => {
      registrarDiag({ evento: 'ai_consent.present_timeout', nivel: 'aviso', codigo: 'ai_consent_present_timeout' });
      giveUp();
    }, PRESENT_TIMEOUT_MS);
  };
  useEffect(() => {
    if (!request) return;
    setShown(true);
    if (!opened.current) openFor(request);
  }, [request]);
  // Desmontada, ninguém responderia: o portão recusa o envio que espera e os próximos voltam recusados na hora.
  useEffect(() => {
    const unregister = registerAiConsentHost();
    return () => {
      clearPresentTimer();
      unregister();
    };
  }, []);
  if (!shown) return null;
  return <Sheet key={round} open={!!request} sizes={['auto', 'large']} scrollable
    onDidPresent={clearPresentTimer}
    onPresentError={giveUp}
    onDismiss={() => {
      clearPresentTimer();
      const closed = opened.current;
      opened.current = null;
      // Já respondido pelos botões, a recusa é ignorada.
      if (closed) answerAiConsent(closed, false);
      const next = currentAiConsentRequest();
      if (next) {
        openFor(next);
        setRound((n) => n + 1);
      } else {
        // Respondida e sem outro pedido, a folha sai da árvore: o aceite é uma vez por aparelho.
        setShown(false);
      }
    }}>
    <AiConsentContent onAnswer={(ok) => {
      haptic.selection();
      clearPresentTimer();
      if (request) answerAiConsent(request, ok);
    }} />
  </Sheet>;
}

function AiConsentContent({ onAnswer }: { onAnswer: (ok: boolean) => void }) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const openPrivacy = () => {
    Linking.openURL(PRIVACY_URL).catch((e: unknown) => toast.erro(e instanceof Error ? e.message : m.erro_desconhecido()));
  };
  // Com fonte ampliada o aviso passa da tela: a rolagem mantém "Continuar" ao alcance.
  return <ScrollView contentContainerStyle={[styles.inner, { paddingBottom: insets.bottom + theme.base.space[4] }]}>
    <Text accessibilityRole="header" style={[styles.title, { color: theme.tokens.text.primary }]}>{m.ai_consent_title()}</Text>
    <Text style={[styles.body, { color: theme.tokens.text.secondary }]}>{m.ai_consent_body()}</Text>
    <View style={styles.items}>
      {ITEMS.map(([icon, text]) => <View key={icon} style={styles.item}>
        <Icon name={icon} size={18} color={theme.tokens.accent.base} />
        <Text style={[styles.itemText, { color: theme.tokens.text.primary }]}>{text()}</Text>
      </View>)}
    </View>
    <Text style={[styles.body, { color: theme.tokens.text.secondary }]}>{m.ai_consent_not_stored()}</Text>
    <Pressable accessibilityRole="link" accessibilityLabel={m.mobile_privacy_policy()} onPress={openPrivacy} style={styles.link}>
      <Text style={[styles.linkText, { color: theme.tokens.accent.base }]}>{m.mobile_privacy_policy()}</Text>
    </Pressable>
    <View style={styles.actions}>
      <Pressable accessibilityRole="button" accessibilityLabel={m.ai_consent_not_now()} onPress={() => onAnswer(false)}
        style={({ pressed }) => [styles.button, { borderWidth: 1, borderColor: theme.tokens.border.subtle }, pressed && { opacity: 0.7 }]}>
        <Text style={[styles.buttonText, { color: theme.tokens.text.primary }]}>{m.ai_consent_not_now()}</Text>
      </Pressable>
      <Pressable accessibilityRole="button" accessibilityLabel={m.ai_consent_continue()} onPress={() => onAnswer(true)}
        style={({ pressed }) => [styles.button, { backgroundColor: theme.tokens.accent.base }, pressed && { opacity: 0.8 }]}>
        <Text style={[styles.buttonText, { color: theme.ink.onAccent }]}>{m.ai_consent_continue()}</Text>
      </Pressable>
    </View>
  </ScrollView>;
}

const styles = StyleSheet.create((theme) => ({
  inner: { padding: theme.base.space[4], gap: theme.base.space[3] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  body: { fontSize: theme.base.text.sm, lineHeight: 20 },
  items: { gap: theme.base.space[2] },
  item: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2] },
  itemText: { flex: 1, fontSize: theme.base.text.sm, lineHeight: 20 },
  link: { minHeight: 44, justifyContent: 'center', alignSelf: 'flex-start' },
  linkText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, textDecorationLine: 'underline' },
  actions: { flexDirection: 'row', gap: theme.base.space[3] },
  button: { flex: 1, minHeight: 48, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.md, borderCurve: 'continuous', paddingHorizontal: theme.base.space[4] },
  buttonText: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
}));
