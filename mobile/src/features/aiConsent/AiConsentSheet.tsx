import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { Linking, Pressable, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Sheet } from '../../ui/Sheet';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { PRIVACY_URL } from '../config/privacy';
import { answerAiConsent, currentAiConsentRequest, subscribeAiConsent, type AiConsentRequest } from './aiConsent';
import * as m from '@hangar/core/src/paraglide/messages';

const ITEMS: [IconName, () => string][] = [
  ['MessageSquare', m.ai_consent_what],
  ['Sparkles', m.ai_consent_where],
];

const declinePending = () => {
  const pending = currentAiConsentRequest();
  if (pending) answerAiConsent(pending, false);
};

/** Na raiz do app: quem abre é o `ensureAiConsent` do primeiro envio. Fechar pelo gesto é "Agora não". */
export function AiConsentHost() {
  const request = useSyncExternalStore(subscribeAiConsent, currentAiConsentRequest);
  // A folha nasce no primeiro pedido e continua montada para a animação de saída.
  const [shown, setShown] = useState(false);
  // Nova montagem da folha: o `present` de um pedido que chega enquanto a anterior fecha é ignorado.
  const [round, setRound] = useState(0);
  // Só o pedido que estava na tela é recusado ao fechar; o fechamento pelos botões já respondeu.
  const presented = useRef<AiConsentRequest | null>(null);
  useEffect(() => { if (request) setShown(true); }, [request]);
  // Desmontada, ninguém responderia: o envio que espera segue como recusado.
  useEffect(() => declinePending, []);
  if (!shown) return null;
  return <Sheet key={round} open={!!request} sizes={['auto', 'large']} scrollable
    onDidPresent={() => { presented.current = currentAiConsentRequest(); }}
    onPresentError={declinePending}
    onDismiss={() => {
      const closed = presented.current;
      presented.current = null;
      if (closed) answerAiConsent(closed, false);
      if (currentAiConsentRequest()) setRound((n) => n + 1);
      // Respondida e sem outro pedido, a folha sai da árvore: o aceite é uma vez por aparelho.
      else setShown(false);
    }}>
    <AiConsentContent onAnswer={(ok) => { haptic.selection(); if (request) answerAiConsent(request, ok); }} />
  </Sheet>;
}

function AiConsentContent({ onAnswer }: { onAnswer: (ok: boolean) => void }) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const openPrivacy = () => {
    Linking.openURL(PRIVACY_URL).catch((e: unknown) => toast.erro(e instanceof Error ? e.message : m.erro_desconhecido()));
  };
  return <View style={[styles.inner, { paddingBottom: insets.bottom + theme.base.space[4] }]}>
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
  </View>;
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
