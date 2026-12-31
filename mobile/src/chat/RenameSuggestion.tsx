import { memo, useCallback, useEffect, useRef, useState } from 'react';
import { Platform, Pressable, Text, View } from 'react-native';
import { useKeyboardState } from 'react-native-keyboard-controller';
import { StyleSheet } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { dismissRenameSuggestion, renameSession, requestRenameSuggestion, requestRenameSuggestionOnce, setSessionDescription, type RenameSuggestionResult } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useAparencia } from '../stores/aparencia';
import { beginVisualRename } from '../features/visual/entries';
import { moveDrafts } from '../stores/drafts';
import { useServers } from '../stores/servers';
import { useSessions } from '../stores/sessions';
import { toast } from '../ui/Toast';

const messageOf = (e: unknown): string => (e instanceof Error ? e.message : String(e));

// Faixa "Renomear para X?" da sessão de nome genérico. Pede a sugestão ao abrir a conversa e, se
// ela saiu fraca, de novo a cada mensagem da pessoa; falha ao gerar não aparece, só falha de ação.
export const RenameSuggestion = memo(function RenameSuggestion({ serverId, name, userMessages }: {
  serverId: string;
  name: string;
  userMessages: number;
}) {
  const router = useRouter();
  const typingOnAndroid = useKeyboardState((state) => Platform.OS === 'android' && state.isVisible);
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  const rowLoaded = useSessions((s) => s.rows.some((r) => r.serverId === serverId && r.name === name));
  const rowSuggestion = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.rename_suggestion ?? null);
  const rowWeak = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.rename_weak === true);
  const descriptionSuggestion = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.description_suggestion?.trim() || null);
  const hasDescription = useSessions((s) => !!s.rows.find((r) => r.serverId === serverId && r.name === name)?.description?.trim());
  const [returned, setReturned] = useState<RenameSuggestionResult | null>(null);
  const [hidden, setHidden] = useState(false);
  const [busy, setBusy] = useState(false);
  // Só a resposta do pedido mais recente vale: a do automático não cobre a do "Outra".
  const latest = useRef(0);

  // A linha que mudou depois do pedido é a sugestão mais nova.
  useEffect(() => { setReturned(null); }, [rowSuggestion, rowWeak]);

  useEffect(() => {
    const row = useSessions.getState().rows.find((r) => r.serverId === serverId && r.name === name);
    if (!server || !row) return;
    const asked = requestRenameSuggestionOnce(server, row, userMessages);
    if (!asked) return;
    const mine = ++latest.current;
    asked.then((s) => { if (s && mine === latest.current) setReturned(s); });
  }, [server, serverId, name, rowLoaded, rowSuggestion, rowWeak, userMessages]);

  const suggestion = hidden ? null : returned?.suggestion ?? rowSuggestion;
  const weak = returned ? returned.weak : rowWeak;

  const again = useCallback(() => {
    if (!server) return;
    setBusy(true);
    const mine = ++latest.current;
    requestRenameSuggestion(server, name, true)
      .then((s) => { if (s && mine === latest.current) setReturned(s); })
      .catch((e: unknown) => toast.erro(messageOf(e)))
      .finally(() => setBusy(false));
  }, [server, name]);

  const apply = useCallback(() => {
    if (!server || !suggestion) return;
    setBusy(true);
    const finishVisualRename = beginVisualRename(serverId, name);
    renameSession(name, suggestion, server)
      .then((r) => {
        toast.ok(r.name);
        useAparencia.getState().renameInOrder(`${serverId}::${name}`, `${serverId}::${r.name}`);
        finishVisualRename(r.name);
        try { moveDrafts(serverId, name, r.name); } catch (e) { toast.erro(messageOf(e)); }
        // `replace`, como a troca de sessão: a conversa de nome antigo não fica na pilha.
        if (r.name !== name) router.replace(`/s/${serverId}/${r.name}` as never);
        // A descrição sugerida só entra na sessão que ainda não tem uma. Depois do nome, sem segurar a troca de tela;
        // a falha vem depois do "ok" e por isso não fica escondida por ele.
        if (descriptionSuggestion && !hasDescription) {
          void setSessionDescription(server, r.name, descriptionSuggestion)
            .catch((e: unknown) => toast.erro(m.session_description_save_failed({ error: messageOf(e) })));
        }
      })
      .catch((e: unknown) => toast.erro(messageOf(e)))
      .finally(() => {
        finishVisualRename();
        setBusy(false);
      });
  }, [server, suggestion, name, serverId, router, descriptionSuggestion, hasDescription]);

  const dismiss = useCallback(() => {
    if (!server) return;
    setBusy(true);
    dismissRenameSuggestion(server, name)
      .then(() => setHidden(true))
      .catch((e: unknown) => toast.erro(messageOf(e)))
      .finally(() => setBusy(false));
  }, [server, name]);

  if (!suggestion || !server || typingOnAndroid) return null;
  return <RenameSuggestionView suggestion={suggestion} description={hasDescription ? null : descriptionSuggestion} weak={weak} busy={busy}
                               onApply={apply} onDismiss={dismiss} onAgain={again} />;
});

// A faixa sem servidor nem loja: a conversa e a animação da novidade desenham esta.
// `applyPressed` mostra o Renomear apertado sem toque (a miniatura não recebe toques).
export function RenameSuggestionView({ suggestion, description = null, weak = false, busy = false, applyPressed = false, onApply, onDismiss, onAgain }: {
  suggestion: string;
  /** Descrição sugerida junto, gravada no Renomear; ausente quando a sessão já tem descrição. */
  description?: string | null;
  weak?: boolean;
  busy?: boolean;
  applyPressed?: boolean;
  onApply: () => void;
  onDismiss: () => void;
  onAgain?: () => void;
}) {
  const title = m.rename_suggest_title({ name: suggestion });
  const label = description ? `${title}. ${m.rename_suggest_description()} ${description}` : title;
  return (
    <View style={styles.wrap} accessibilityLabel={label}>
      <View style={styles.head}>
        <Text style={styles.title} numberOfLines={2}>{title}</Text>
        {description ? (
          <Text style={styles.description} numberOfLines={2}>
            <Text style={styles.descriptionLabel}>{m.rename_suggest_description()}</Text> {description}
          </Text>
        ) : null}
        {weak && <Text style={styles.weak}>{m.rename_suggest_weak()}</Text>}
      </View>
      <View style={styles.actions}>
        {onAgain && (
          <Pressable onPress={onAgain} disabled={busy} accessibilityRole="button" accessibilityState={{ disabled: busy }}
                     style={({ pressed }) => [styles.btn, styles.secondary, pressed && styles.pressed, busy && styles.off]}>
            <Text style={styles.secondaryText}>{m.rename_suggest_again()}</Text>
          </Pressable>
        )}
        <Pressable onPress={onDismiss} disabled={busy} accessibilityRole="button" accessibilityState={{ disabled: busy }}
                   style={({ pressed }) => [styles.btn, styles.secondary, pressed && styles.pressed, busy && styles.off]}>
          <Text style={styles.secondaryText}>{m.rename_suggest_dismiss()}</Text>
        </Pressable>
        <Pressable onPress={onApply} disabled={busy} accessibilityRole="button" accessibilityState={{ disabled: busy, busy }}
                   style={({ pressed }) => [styles.btn, styles.primary, (pressed || applyPressed) && styles.primaryPressed, busy && styles.off]}>
          <Text style={styles.primaryText}>{m.rename_suggest_apply()}</Text>
        </Pressable>
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  wrap: {
    flexDirection: 'row',
    flexWrap: 'wrap',
    alignItems: 'center',
    gap: theme.base.space[2],
    marginHorizontal: theme.base.space[3],
    marginBottom: theme.base.space[2],
    paddingVertical: theme.base.space[2],
    paddingHorizontal: theme.base.space[3],
    borderWidth: 1,
    borderLeftWidth: 3,
    borderColor: theme.tokens.border.default,
    borderLeftColor: theme.tokens.accent.base,
    borderRadius: theme.base.radius.md,
  },
  head: { flexGrow: 1, flexShrink: 1, minWidth: 160 },
  title: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
    color: theme.tokens.text.primary,
  },
  weak: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  description: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  descriptionLabel: { fontWeight: theme.base.weight.semibold },
  actions: { flexDirection: 'row', gap: theme.base.space[2], marginLeft: 'auto' },
  btn: {
    minHeight: 44,
    paddingHorizontal: theme.base.space[3],
    borderWidth: 1,
    borderRadius: theme.base.radius.lg,
    alignItems: 'center',
    justifyContent: 'center',
  },
  secondary: { borderColor: theme.tokens.border.default },
  secondaryText: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  pressed: { backgroundColor: theme.tokens.bg.hover },
  primary: { backgroundColor: theme.tokens.accent.base, borderColor: theme.tokens.accent.base },
  primaryPressed: { backgroundColor: theme.tokens.accent.press, borderColor: theme.tokens.accent.press },
  primaryText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.ink.onAction },
  off: { opacity: 0.45 },
}));
