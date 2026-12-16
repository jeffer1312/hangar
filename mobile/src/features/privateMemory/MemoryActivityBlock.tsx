import { useState } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import type { DreamRunSummary, MemoryActivity } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { usePalette } from '../assistant/AssistantPageParts';
import { Foot, Group, Section, SectionLink, StateRow } from './pageParts';
import { activityLine, activityTime } from './memoryPageModel';
import type { Load } from './useMemoryPage';

/** Quantas linhas aparecem antes do "Ver tudo", como no mock. */
const FIRST = 3;

/** "Atividade recente": sonhos, o que os agentes consultaram e guardaram e o que você ensinou. */
export function MemoryActivityBlock({ activity, runs, onRetry }: { activity: Load<MemoryActivity>; runs: DreamRunSummary[] | null; onRetry: () => void }) {
  const p = usePalette();
  const [all, setAll] = useState(false);
  const title = m.mobile_memory_activity();
  if (activity.kind === 'off') return <Section title={title}><StateRow text={m.mobile_memory_off_hint()} /></Section>;
  if (activity.kind === 'loading') return <Section title={title}><StateRow text={m.comum_carregando()} /></Section>;
  if (activity.kind === 'error') {
    return <Section title={title}><StateRow error text={activity.text} retryLabel={m.lista_tentar_novamente()} onRetry={onRetry} /></Section>;
  }
  const { items, dream_unavailable } = activity.data;
  const shown = all ? items : items.slice(0, FIRST);
  return (
    <Section title={title} right={items.length > FIRST
      ? <SectionLink label={all ? m.mobile_memory_activity_less() : m.mobile_memory_activity_all()} onPress={() => setAll((v) => !v)} /> : null}>
      {!items.length ? <StateRow text={m.mobile_memory_activity_empty()} /> : <Group>
        {shown.map((item, i) => {
          const line = activityLine(item, runs ?? []);
          return (
            <View key={`${item.at}:${i}`} style={styles.row} accessible>
              <Text style={[styles.tm, { color: p.ter }]}>{activityTime(item.at)}</Text>
              <Text style={[styles.text, { color: p.ink }]}>
                <Text style={styles.lead}>{line.lead}</Text>{line.rest ? `${line.sep}${line.rest}` : ''}
              </Text>
            </View>
          );
        })}
      </Group>}
      {dream_unavailable ? <Foot>{m.mobile_memory_activity_dream_unavailable()}</Foot> : null}
    </Section>
  );
}

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3], paddingVertical: theme.base.space[2],
    paddingHorizontal: theme.base.space[3], minHeight: 40 },
  tm: { width: 46, fontSize: theme.base.text.xs, lineHeight: 20, fontVariant: ['tabular-nums'] },
  text: { flex: 1, minWidth: 0, fontSize: theme.base.text.xs, lineHeight: 20 },
  lead: { fontWeight: theme.base.weight.bold },
}));
