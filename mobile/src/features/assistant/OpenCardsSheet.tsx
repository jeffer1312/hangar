import { useCallback, useEffect, useState } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  dismissAssistantCardsBatch, errorText, folderLabel, getAssistantMessages, listOpenAssistantCards, newAssistantDismissalId, providerName,
  type AssistantCard, type OpenAssistantCard, type Provider, type Server,
} from '@hangar/core';
import { Sheet } from '../../ui/Sheet';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { Pill } from '../config/PageHeader';
import { Notice } from '../machines/parts';
import { withAlpha } from '../config/colors';
import { errorStatus, hhmm, setAssistantCounts } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

export interface BatchDismissResult {
  dismissal: string;
  ids: string[];
  cards: AssistantCard[];
  partialError?: string;
}

function cardSummary(card: AssistantCard): { isAction: boolean; title: string; detail: string | null } {
  if (card.type === 'task') {
    const parts = [card.provider ? providerName(card.provider as Provider) : '', card.cwd ? folderLabel(card.cwd) : ''].filter(Boolean);
    return { isAction: false, title: card.title, detail: parts.length ? parts.join(' · ') : null };
  }
  const lines = card.preview.split('\n').map((l) => l.trim()).filter(Boolean);
  if (card.integration === 'Hangar' && lines.length) {
    return { isAction: true, title: lines[0].replace(/:$/, ''), detail: lines[1] ?? null };
  }
  return { isAction: true, title: `${card.integration} · ${card.tool}`, detail: lines[0] ?? null };
}

function expiresHint(expiresAt: string | null | undefined): string | null {
  if (!expiresAt) return null;
  const ms = Date.parse(expiresAt) - Date.now();
  if (!Number.isFinite(ms) || ms <= 0) return null;
  const hours = Math.floor(ms / 3_600_000);
  return hours <= 1 ? m.assistant_cards_inbox_expires_soon() : m.assistant_cards_inbox_expires_hours({ hours });
}

/** Folha com a lista centralizada de cartões abertos: seleção múltipla, ignorar um / escolhidos / todos. */
export function OpenCardsSheet({
  open, server, onDismiss, onBatchDismissed,
}: {
  open: boolean;
  server: Server;
  onDismiss: () => void;
  onBatchDismissed: (result: BatchDismissResult) => void;
}) {
  // O TrueSheet desenha filhos mesmo fechado: nasce só na primeira abertura.
  const [mounted, setMounted] = useState(false);
  if (open && !mounted) setMounted(true);
  if (!mounted) return null;
  return (
    <Sheet open={open} sizes={['medium', 'large']} scrollable onDismiss={onDismiss}>
      {open ? <OpenCardsBody server={server} onBatchDismissed={onBatchDismissed} /> : null}
    </Sheet>
  );
}

function OpenCardsBody({
  server, onBatchDismissed,
}: {
  server: Server;
  onBatchDismissed: (result: BatchDismissResult) => void;
}) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const [items, setItems] = useState<OpenAssistantCard[] | null>(null);
  const [error, setError] = useState('');
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    setError('');
    try {
      const res = await listOpenAssistantCards(server);
      setItems(res.cards);
      setAssistantCounts(server.id, res.open_cards, res.unseen_cards);
      const live = new Set(res.cards.map((x) => x.card.id));
      setSelected((prev) => new Set([...prev].filter((id) => live.has(id))));
    } catch (e) {
      setError(errorText(e));
    }
  }, [server]);

  useEffect(() => { void load(); }, [load]);

  const toggle = (id: string) => {
    haptic.selection();
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const allIds = items?.map((x) => x.card.id) ?? [];
  const allSelected = allIds.length > 0 && selected.size >= allIds.length;
  const toggleAll = () => {
    haptic.selection();
    setSelected(allSelected ? new Set() : new Set(allIds));
  };

  const dismissIds = async (ids: readonly string[]) => {
    if (!ids.length || busy) return;
    setBusy(true);
    setError('');
    // Gera e retém o id do descarte antes do envio para preservar Desfazer em falha incerta ou parcial.
    const dismissal = newAssistantDismissalId();
    const dismissedCards: AssistantCard[] = [];
    const dismissedIds = new Set<string>();
    try {
      const res = await dismissAssistantCardsBatch(server, ids, {
        reason: 'later',
        dismissal,
        onChunk: (chunk) => {
          dismissedCards.length = 0;
          dismissedCards.push(...chunk.cards);
          for (const c of chunk.cards) dismissedIds.add(c.id);
          setAssistantCounts(server.id, chunk.open_cards, chunk.unseen_cards);
        },
      });
      const dropped = new Set(res.cards.map((c) => c.id));
      setItems((prev) => prev?.filter((x) => !dropped.has(x.card.id)) ?? prev);
      setSelected((prev) => new Set([...prev].filter((id) => !dropped.has(id))));
      setAssistantCounts(server.id, res.open_cards, res.unseen_cards);
      if (res.cards.length < ids.length) {
        // Algum cartão já tinha fechado noutro aparelho ou vencido: sincroniza a lista.
        void load();
      }
      if (res.cards.length) {
        haptic.success();
        onBatchDismissed({ dismissal: res.dismissal || dismissal, ids: res.cards.map((c) => c.id), cards: res.cards });
      }
    } catch (e) {
      haptic.error();
      // Falha incerta (rede/timeout): confirma pelo `dismissal` gravado nas mensagens
      // (nunca pela simples ausência na lista de abertos, que pode vir de outro aparelho).
      if (!errorStatus(e)) {
        try {
          const wanted = new Set(ids);
          const page = await getAssistantMessages(server, { limit: 100 });
          for (const msg of page.messages) {
            const c = msg.card;
            if (c && wanted.has(c.id) && c.state === 'hidden' && c.dismissal === dismissal && !dismissedIds.has(c.id)) {
              dismissedIds.add(c.id);
              dismissedCards.push(c);
            }
          }
          const check = await listOpenAssistantCards(server);
          setItems(check.cards);
          setAssistantCounts(server.id, check.open_cards, check.unseen_cards);
          const stillOpen = new Set(check.cards.map((x) => x.card.id));
          setSelected((prev) => new Set([...prev].filter((id) => stillOpen.has(id))));
        } catch { /* mantém erro original */ }
      }
      const msg = errorText(e);
      if (dismissedIds.size > 0) {
        onBatchDismissed({ dismissal, ids: [...dismissedIds], cards: dismissedCards, partialError: msg });
      }
      setError(msg);
    } finally {
      setBusy(false);
    }
  };

  return (
    <View style={[styles.wrap, { paddingBottom: insets.bottom + theme.base.space[4] }]}>
      <View style={styles.header}>
        <View style={styles.titleRow}>
          <Icon name="Lightbulb" size={18} color={theme.tokens.accent.base} />
          <Text style={styles.title}>{m.assistant_cards_inbox_title()}</Text>
          {items && items.length > 0 ? (
            <View style={[styles.countPill, { backgroundColor: withAlpha(theme.tokens.accent.base, 0.14) }]}>
              <Text style={[styles.countText, { color: theme.tokens.accent.base }]}>{items.length}</Text>
            </View>
          ) : null}
        </View>
        {allIds.length > 0 ? (
          <View style={styles.toolbar}>
            <Pill
              label={allSelected ? m.assistant_cards_inbox_clear_selection() : m.assistant_cards_inbox_select_all()}
              onPress={toggleAll}
              disabled={busy}
            />
            {selected.size > 0 ? (
              <Pill
                label={m.assistant_cards_inbox_ignore_selected({ count: selected.size })}
                onPress={() => void dismissIds([...selected])}
                disabled={busy}
              />
            ) : null}
            <Pill
              label={m.assistant_cards_inbox_ignore_all()}
              onPress={() => void dismissIds(allIds)}
              disabled={busy}
            />
          </View>
        ) : null}
        {error ? <Notice text={error} error /> : null}
      </View>

      {items === null ? (
        error ? (
          <View style={styles.centered}>
            <Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void load()} />
          </View>
        ) : (
          <View style={styles.centered}>
            <ActivityIndicator />
            <Text style={styles.muted}>{m.assistant_loading()}</Text>
          </View>
        )
      ) : items.length === 0 ? (
        <View style={styles.centered}>
          <Icon name="Check" size={22} color={theme.tokens.text.muted} />
          <Text style={styles.muted}>{m.assistant_cards_inbox_empty()}</Text>
        </View>
      ) : (
        <ScrollView contentContainerStyle={styles.list}>
          {items.map((item) => {
            const { card } = item;
            const checked = selected.has(card.id);
            const { isAction, title, detail } = cardSummary(card);
            const exp = expiresHint(card.expires_at);
            return (
              <View
                key={card.id}
                style={[
                  styles.row,
                  {
                    backgroundColor: checked ? withAlpha(theme.tokens.accent.base, 0.1) : theme.tokens.bg.surface,
                    borderColor: checked ? withAlpha(theme.tokens.accent.base, 0.45) : theme.tokens.border.subtle,
                  },
                ]}
              >
                <Pressable
                  onPress={() => toggle(card.id)}
                  hitSlop={theme.base.space[2]}
                  style={styles.checkHit}
                  accessibilityRole="checkbox"
                  accessibilityState={{ checked }}
                  accessibilityLabel={title}
                >
                  <View
                    style={[
                      styles.checkbox,
                      {
                        borderColor: checked ? theme.tokens.accent.base : theme.tokens.border.default,
                        backgroundColor: checked ? theme.tokens.accent.base : 'transparent',
                      },
                    ]}
                  >
                    {checked ? <Icon name="Check" size={12} color={theme.ink.onAccent} /> : null}
                  </View>
                </Pressable>
                <View style={styles.rowBody}>
                  <View style={styles.meta}>
                    <View
                      style={[
                        styles.kindPill,
                        { backgroundColor: isAction ? withAlpha(theme.tokens.status.warning, 0.15) : theme.tokens.bg.elevated },
                      ]}
                    >
                      <Text style={[styles.kindText, { color: isAction ? theme.tokens.status.warning : theme.tokens.text.secondary }]}>
                        {isAction ? m.assistant_cards_inbox_type_action() : m.assistant_cards_inbox_type_task()}
                      </Text>
                    </View>
                    <Text style={styles.time}>{hhmm(new Date(item.at))}</Text>
                    {exp ? <Text style={styles.time}>· {exp}</Text> : null}
                  </View>
                  <Text style={styles.rowTitle} numberOfLines={2}>{title}</Text>
                  {detail ? <Text style={styles.rowDetail} numberOfLines={1}>{detail}</Text> : null}
                </View>
                <Pressable
                  onPress={() => void dismissIds([card.id])}
                  disabled={busy}
                  hitSlop={theme.base.space[2]}
                  style={styles.ignoreHit}
                  accessibilityRole="button"
                  accessibilityLabel={`${m.assistant_cards_inbox_ignore_one()} ${title}`}
                >
                  <Text style={[styles.ignoreText, { color: theme.tokens.text.secondary }]}>{m.assistant_cards_inbox_ignore_one()}</Text>
                </Pressable>
              </View>
            );
          })}
        </ScrollView>
      )}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  wrap: { flex: 1, paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[3] },
  header: { gap: theme.base.space[2], paddingBottom: theme.base.space[3] },
  titleRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  countPill: { paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full },
  countText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] },
  toolbar: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  centered: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[6] },
  muted: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary, textAlign: 'center' },
  list: { gap: theme.base.space[2], paddingBottom: theme.base.space[4] },
  row: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.lg, borderWidth: 1 },
  checkHit: { minWidth: theme.base.space[8], minHeight: theme.base.space[8], alignItems: 'center', justifyContent: 'center' },
  checkbox: { width: theme.base.space[5], height: theme.base.space[5], borderRadius: theme.base.radius.xs, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  rowBody: { flex: 1, gap: theme.base.space[1] },
  meta: { flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap', gap: theme.base.space[1.5] },
  kindPill: { paddingHorizontal: theme.base.space[1.5], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.xs },
  kindText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
  time: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  rowTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  rowDetail: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  ignoreHit: { minWidth: theme.base.space[10], minHeight: theme.base.space[10], alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[2] },
  ignoreText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
}));
