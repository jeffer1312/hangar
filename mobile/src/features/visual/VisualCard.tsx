import { memo, useCallback, useMemo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { Image } from 'expo-image';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { visualImageSource, visualPath, visualPercent, type Server, type VisualPair } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { superficie } from '../../theme/superficie';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useTourAnchor } from '../tour/TourAnchor';
import * as m from '../../paraglide/messages';

// Miniatura no tamanho do print, cortada no topo quando a página é alta: é o topo que a pessoa reconhece.
const THUMB_MAX_RATIO = 0.75;

const Thumb = memo(function Thumb({ source, width, ratio }: { source: { uri: string; headers: Record<string, string> }; width: number; ratio: number }) {
  const { theme } = useUnistyles();
  const [broken, setBroken] = useState(false);
  const height = Math.round(width * Math.min(ratio, THUMB_MAX_RATIO));
  return (
    <View style={[styles.thumb, { width, height }]}>
      {broken ? <Icon name="ImageOff" size={14} color={theme.tokens.text.muted} />
        : <Image source={source} recyclingKey={source.uri} contentFit="cover" contentPosition="top" transition={120}
          onError={() => setBroken(true)} style={{ width, height }} />}
    </View>
  );
});

/**
 * Uma tela comparada: miniatura antes → depois, caminho e quanto mudou. `long` diz "14% mudou" (aba Revisão);
 * no cartão estreito da conversa fica só "14%".
 */
export const VisualPairLine = memo(function VisualPairLine({ pair, server, name, index, thumb, long = false, onPress }: {
  pair: VisualPair;
  server: Server;
  name: string;
  index: number;
  thumb: number;
  long?: boolean;
  onPress: (index: number) => void;
}) {
  const { theme } = useUnistyles();
  const before = useMemo(() => visualImageSource(server, name, pair, 'before'), [server, name, pair]);
  const after = useMemo(() => visualImageSource(server, name, pair, 'after'), [server, name, pair]);
  const path = visualPath(pair.url);
  const pct = visualPercent(pair.changed);
  const changed = m.visual_changed({ pct });
  const ratio = pair.height / pair.width;
  return (
    <Pressable onPress={() => onPress(index)} accessibilityRole="button" accessibilityLabel={`${path}, ${changed}`}
      accessibilityHint={m.visual_open()} style={({ pressed }) => [styles.line, pressed && styles.pressed]}>
      <Thumb source={before} width={thumb} ratio={ratio} />
      <Icon name="ArrowRight" size={12} color={theme.tokens.text.muted} />
      <Thumb source={after} width={thumb} ratio={ratio} />
      <Text style={styles.path} numberOfLines={1} ellipsizeMode="middle">{path}</Text>
      <Text style={styles.pct}>{long ? changed : pct}</Text>
    </Pressable>
  );
});

/** Cartão no fim do turno: uma linha por tela comparada; tocar abre a comparação naquela tela. */
export const VisualTurnCard = memo(function VisualTurnCard({ pairs, serverId, sessionName, onOpen, tour = false }: {
  pairs: VisualPair[];
  serverId: string;
  sessionName: string;
  onOpen: (ids: string[], index: number) => void;
  /** Só o cartão mais novo leva a dica do tour. */
  tour?: boolean;
}) {
  const { theme } = useUnistyles();
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  const anchor = useTourAnchor(tour ? 'visual-card' : null);
  const ids = useMemo(() => pairs.map((p) => p.id), [pairs]);
  const open = useCallback((index: number) => { haptic.selection(); onOpen(ids, index); }, [ids, onOpen]);
  if (!server) return null;
  const title = pairs.length === 1 ? m.visual_card_title_one() : m.visual_card_title({ count: pairs.length });
  return (
    <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false} style={styles.card}>
      <Pressable onPress={() => open(0)} accessibilityRole="button" accessibilityLabel={title} accessibilityHint={m.visual_open()}
        style={({ pressed }) => [styles.head, pressed && styles.pressed]}>
        <Icon name="Columns2" size={15} color={theme.tokens.text.secondary} />
        <Text style={styles.title} numberOfLines={1}>{title}</Text>
        <Icon name="ChevronRight" size={15} color={theme.tokens.text.muted} />
      </Pressable>
      {pairs.map((pair, k) => (
        <VisualPairLine key={pair.id} pair={pair} server={server} name={sessionName} index={k} thumb={58} onPress={open} />
      ))}
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  card: { gap: theme.base.space[1], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderWidth: 1,
    borderColor: theme.tokens.border.default, backgroundColor: superficie(theme) },
  head: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.sm },
  title: { flex: 1, ...theme.type.label, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  line: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.sm },
  pressed: { backgroundColor: theme.tokens.fillSubtle },
  thumb: { overflow: 'hidden', alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.xs, borderWidth: 1,
    borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.fillSubtle },
  path: { flex: 1, minWidth: 0, ...theme.type.mono, color: theme.tokens.text.muted },
  pct: { ...theme.type.meta, fontWeight: theme.base.weight.semibold, color: theme.tokens.status.warning, fontVariant: ['tabular-nums'] },
}));
