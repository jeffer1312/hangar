import { memo } from 'react';
import { Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { SubagentCall } from '@hangar/core';
import { superficie } from '../theme/superficie';
import { Icon } from '../ui/Icon';
import { useTourAnchor } from '../features/tour/TourAnchor';
import { groupFacts, subagentName, SubagentRow, useSubagents, type Subagent } from './SubagentRow';

/** A caixa com as linhas prontas, sem ler a lista de sessões: a novidade usa a mesma. */
export function SubagentGroup({ items, onOpen, anchor, elapsed }: {
  items: readonly Subagent[]; onOpen: (item: Subagent) => void; anchor?: ReturnType<typeof useTourAnchor>; elapsed?: number;
}) {
  const { theme } = useUnistyles();
  const { title, facts, waiting } = groupFacts(items);
  return (
    <View ref={anchor?.ref} onLayout={anchor?.onLayout} collapsable={false} style={[styles.box, { borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.8) }]}>
      <View style={styles.head} accessible accessibilityRole="header" accessibilityLabel={[title, facts].filter(Boolean).join(', ')}>
        <Icon name="Bot" size={15} color={theme.tokens.text.secondary} />
        <Text style={[styles.title, { color: theme.tokens.text.primary }]}>{title}</Text>
        {facts ? <Text style={[styles.facts, { color: waiting ? theme.tokens.pill.input.fg : theme.tokens.text.secondary }]} numberOfLines={1}>{facts}</Text> : null}
      </View>
      {items.map((item, i) => <SubagentRow key={i} item={item} elapsed={elapsed} onOpen={() => onOpen(item)} />)}
    </View>
  );
}

/** Os subagentes abertos em sequência, no lugar das chamadas: sempre fechado, o toque abre a conversa de cada um. */
export const SubagentCard = memo(function SubagentCard({ serverId, parent, calls, tour = false }: {
  serverId: string; parent: string; calls: readonly SubagentCall[];
  /** Só o cartão mais novo leva a dica do tour. */
  tour?: boolean;
}) {
  const router = useRouter();
  const items = useSubagents(serverId, parent, calls);
  const anchor = useTourAnchor(tour ? 'subagent-group' : null);
  return <SubagentGroup items={items} anchor={anchor}
    onOpen={(item) => router.push(`/s/${serverId}/${encodeURIComponent(subagentName(item))}` as never)} />;
});

const styles = StyleSheet.create((theme) => ({
  box: { width: '100%', maxWidth: 860, padding: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 32, paddingHorizontal: theme.base.space[2] },
  title: { flexShrink: 0, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  facts: { flexShrink: 1, fontSize: theme.base.text.xs },
}));
