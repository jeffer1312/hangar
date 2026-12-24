import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { WorkflowSummary } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../../theme/superficie';
import { Icon } from '../../ui/Icon';
import { Section } from './ActivityParts';

interface Props {
  workflows: WorkflowSummary[];
  onSelect: (runId: string) => void;
}

function fmtTokens(n: number): string {
  if (!n) return '0';
  return n < 1000 ? String(n) : `${(n / 1000).toFixed(1)}k`;
}

export function WorkflowList({ workflows, onSelect }: Props) {
  const { theme } = useUnistyles();
  if (!workflows.length) return null;
  return (
    <Section title={m.atividade_workflows()} count={workflows.length}>
      {workflows.map((w) => (
        <Pressable
          key={w.runId}
          onPress={() => onSelect(w.runId)}
          style={[styles.card, { backgroundColor: superficie(theme), borderColor: theme.tokens.border.subtle }]}
          accessibilityRole="button"
          accessibilityLabel={w.name}
        >
          <View style={[styles.icon, { backgroundColor: w.running ? 'transparent' : superficie(theme, 0.8) }]}>
            <Text style={[styles.iconText, { color: w.running ? theme.tokens.accent.base : theme.tokens.status.success }]}>{w.running ? '◐' : '✓'}</Text>
          </View>
          <View style={styles.body}>
            <Text style={[styles.name, { color: theme.tokens.text.primary }]} numberOfLines={1}>
              {w.name}
            </Text>
            <Text style={[styles.meta, { color: theme.tokens.text.muted }]} numberOfLines={1}>
              {w.agentCount} {m.atividade_agentes()} · {fmtTokens(w.totalTokens)} {m.ctx_tokens()}
              {w.phaseCount ? ` · ${w.phaseCount} ${m.atividade_fases_curto()}` : ''}
            </Text>
          </View>
          <View style={[styles.badge, { backgroundColor: superficie(theme, 0.8) }]}>
            <Text style={[styles.badgeText, { color: w.running ? theme.tokens.accent.base : theme.tokens.text.muted }]}>{w.running ? m.atividade_rodando() : m.atividade_concluido()}</Text>
          </View>
          <Icon name="ChevronRight" size={16} color={theme.tokens.text.muted} />
        </Pressable>
      ))}
    </Section>
  );
}

const styles = StyleSheet.create((theme) => ({
  card: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    padding: theme.base.space[3],
    borderWidth: 1,
    borderRadius: theme.base.radius.lg,
  },
  icon: {
    width: 28,
    height: 28,
    borderRadius: theme.base.radius.full,
    alignItems: 'center',
    justifyContent: 'center',
  },
  iconText: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.bold,
  },
  body: {
    flex: 1,
    gap: theme.base.space[0.5],
    minWidth: 0,
  },
  name: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
  },
  meta: {
    fontSize: theme.base.text.xs,
    fontVariant: ['tabular-nums'],
  },
  badge: {
    paddingHorizontal: theme.base.space[2],
    paddingVertical: 1,
    borderRadius: theme.base.radius.full,
  },
  badgeText: {
    fontSize: theme.base.text.xxxs,
    fontWeight: theme.base.weight.semibold,
  },
}));
