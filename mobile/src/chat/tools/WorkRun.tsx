import { memo, useContext, useEffect, useLayoutEffect, useMemo, useState } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { ChatEvent } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import type { Ferramentas } from '../../stores/aparencia';
import { ThinkingBlock } from '../ThinkingBlock';
import { MoreLines } from './MoreLines';
import { ToolCard } from './ToolCard';
import { WORK_PAGE, WorkDetailContext, workKey, workLines } from './workDetail';

/** As linhas de um trecho resumido, buscadas em partes a partir da abertura. */
export const WorkRun = memo(function WorkRun({ summary, look, onOpen, onExpand }: {
  summary: ChatEvent;
  look: Ferramentas;
  onOpen: (use: ChatEvent) => void;
  onExpand?: () => void;
}) {
  const { theme } = useUnistyles();
  const { details, load } = useContext(WorkDetailContext);
  const detail = details[workKey(summary)];
  const [shown, setShown] = useState(WORK_PAGE);
  useEffect(() => { load(summary); }, [load, summary]);
  const events = detail?.events;
  const { lines, results } = useMemo(() => ({
    lines: events?.filter((ev) => ev.kind !== 'tool_result') ?? [],
    results: new Map(events?.flatMap((ev) => (ev.kind === 'tool_result' && ev.tool_use_id ? [[ev.tool_use_id, ev] as const] : []))),
  }), [events]);
  // O indicador é baixo e a lista volta a acompanhar o fim enquanto ele roda: as linhas que chegam pausam de novo.
  useLayoutEffect(() => { if (lines.length) onExpand?.(); }, [lines.length, onExpand]);
  const total = summary.work ? workLines(summary.work) : 0;
  const showMore = () => {
    onExpand?.();
    const next = shown + WORK_PAGE;
    setShown(next);
    if (lines.length < Math.min(next, total)) load(summary, true);
  };

  return (
    <>
      {lines.slice(0, shown).map((ev) => (ev.kind === 'thinking'
        ? <ThinkingBlock key={ev.id} ev={ev} />
        : <ToolCard key={ev.id} use={ev} result={results.get(ev.tool_use_id ?? '') ?? null} onPress={onOpen} look={look} onExpand={onExpand} />))}
      {detail?.state === 'failed' ? (
        <Pressable onPress={() => load(summary)} style={styles.action} accessibilityRole="button">
          <Text style={[styles.actionText, { color: theme.tokens.status.warning }]}>{m.mobile_work_failed()}</Text>
        </Pressable>
      ) : detail?.state !== 'ready' ? (
        <View style={styles.action} accessibilityLabel={m.comum_carregando()}><ActivityIndicator size="small" /></View>
      ) : total > shown ? <MoreLines label={m.native_show_more()} onPress={showMore} /> : null}
    </>
  );
});

const styles = StyleSheet.create((theme) => ({
  action: { minHeight: 44, justifyContent: 'center', alignItems: 'flex-start', paddingHorizontal: theme.base.space[1] },
  actionText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
}));
