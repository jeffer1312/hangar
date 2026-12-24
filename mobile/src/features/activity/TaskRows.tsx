import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { Activity } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Card, Section } from './ActivityParts';

interface Props {
  tasks: Activity['tasks'];
}

function mark(status: string): string {
  if (status === 'completed') return '✓';
  if (status === 'in_progress') return '◐';
  return '○';
}

export function TaskRows({ tasks }: Props) {
  const { theme } = useUnistyles();
  if (!tasks.length) return null;
  return (
    <Section title={m.atividade_tarefas()} count={`${tasks.filter((t) => t.status === 'completed').length}/${tasks.length}`}>
      <Card><View style={styles.rows}>
      {tasks.map((t) => (
        <View
          key={t.id}
          style={styles.row}
          accessibilityRole="text"
          accessibilityLabel={`${mark(t.status)} ${t.title}`}
        >
          <Text
            style={[
              styles.mark,
              t.status === 'completed'
                ? { color: theme.tokens.status.success }
                : t.status === 'in_progress'
                  ? { color: theme.tokens.accent.base }
                  : { color: theme.tokens.text.muted },
            ]}
          >
            {mark(t.status)}
          </Text>
          <Text style={[styles.text, { color: t.status === 'in_progress' ? theme.tokens.text.primary : theme.tokens.text.secondary }]} numberOfLines={1}>
            {t.status === 'in_progress' && t.activeForm ? t.activeForm : t.title}
          </Text>
        </View>
      ))}
      </View></Card>
    </Section>
  );
}

const styles = StyleSheet.create((theme) => ({
  rows: {
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[2],
  },
  row: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    minHeight: 28,
  },
  mark: {
    width: 20,
    textAlign: 'center',
    fontSize: theme.base.text.sm,
  },
  text: {
    flex: 1,
    fontSize: theme.base.text.sm,
    minWidth: 0,
  },
}));
