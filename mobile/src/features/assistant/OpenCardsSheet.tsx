import { useEffect, useState } from 'react';
import { ActivityIndicator, ScrollView, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { Server } from '@hangar/core';
import { Sheet } from '../../ui/Sheet';
import { Icon } from '../../ui/Icon';
import { Pill } from '../config/PageHeader';
import { Notice } from '../machines/parts';
import { withAlpha } from '../config/colors';
import { OpenCardRows, OpenCardsToolbar, useOpenCards, type BatchDismissResult } from './OpenCardsList';
import { PendingInbox, type InboxHandlers } from './PendingInbox';
import * as m from '@hangar/core/src/paraglide/messages';

/** Folha do que espera o dono: com `inbox`, as pendências pela ação de cada uma e os cartões soltos; sem ele (servidor
 * anterior a `ASSISTANT_PENDING_INBOX_API`), só os cartões abertos. */
export function OpenCardsSheet({
  open, server, inbox, onDismiss, onBatchDismissed,
}: {
  open: boolean;
  server: Server;
  inbox: InboxHandlers | null;
  onDismiss: () => void;
  onBatchDismissed: (result: BatchDismissResult) => void;
}) {
  // O TrueSheet desenha filhos mesmo fechado: nasce só na primeira abertura.
  const [mounted, setMounted] = useState(false);
  if (open && !mounted) setMounted(true);
  if (!mounted) return null;
  return (
    <Sheet open={open} sizes={['medium', 'large']} scrollable onDismiss={onDismiss}>
      {!open ? null : inbox ? <PendingInbox server={server} handlers={inbox} onBatchDismissed={onBatchDismissed} />
        : <OpenCardsBody server={server} onBatchDismissed={onBatchDismissed} />}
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
  const cards = useOpenCards(server, onBatchDismissed);
  const { items, error, load } = cards;
  useEffect(() => { void load(); }, [load]);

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
        <OpenCardsToolbar state={cards} items={items ?? []} />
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
          <OpenCardRows state={cards} items={items} />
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
  centered: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[6] },
  muted: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary, textAlign: 'center' },
  list: { gap: theme.base.space[2], paddingBottom: theme.base.space[4] },
}));
