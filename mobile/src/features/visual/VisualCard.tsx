import { memo, useCallback, useMemo, useState, type ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import { Image } from 'expo-image';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { visualImageSource, visualPath, visualPercent, type Server, type VisualPair } from '@hangar/core';
import { thumbWidth } from '../../chat/thumbs';
import { useServers } from '../../stores/servers';
import { superficie } from '../../theme/superficie';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useTourAnchor } from '../tour/TourAnchor';
import * as m from '@hangar/core/src/paraglide/messages';

// Miniatura no tamanho do print, cortada no topo quando a página é alta: é o topo que a pessoa reconhece.
const THUMB_MAX_RATIO = 0.75;
/** Largura das miniaturas no cartão da conversa. */
export const VISUAL_CARD_THUMB = 58;

/** `drawing` ocupa o lugar da imagem: a novidade da atualização desenha a página em vez de buscá-la. */
export const VisualThumb = memo(function VisualThumb({ source, width, ratio, drawing }: {
  source: { uri: string; headers: Record<string, string> };
  width: number;
  ratio: number;
  drawing?: ReactNode;
}) {
  const { theme } = useUnistyles();
  // A falha vale para a fonte que falhou: outra URL ou outro token tenta de novo.
  const identity = `${source.uri}\n${JSON.stringify(source.headers)}`;
  const [failed, setFailed] = useState<string | null>(null);
  const broken = failed === identity;
  const height = Math.round(width * Math.min(ratio, THUMB_MAX_RATIO));
  return (
    <View style={[styles.thumb, { width, height }]}>
      {drawing ? <View style={{ width, height }}>{drawing}</View>
        : broken ? <Icon name="ImageOff" size={14} color={theme.tokens.text.muted} />
        : <Image source={source} recyclingKey={source.uri} contentFit="cover" contentPosition="top" transition={120}
          onError={() => setFailed(identity)} style={{ width, height }} />}
    </View>
  );
});

/** A linha de uma tela com as miniaturas já montadas: "/pedidos" e quanto mudou. */
export function VisualPairRow({ before, after, path, changed, pct, long = false, onPress }: {
  before: ReactNode;
  after: ReactNode;
  path: string;
  /** "14% mudou": o nome acessível e o texto da linha longa. */
  changed: string;
  pct: string;
  long?: boolean;
  onPress: () => void;
}) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={`${path}, ${changed}`}
      accessibilityHint={m.visual_open()} style={({ pressed }) => [styles.line, pressed && styles.pressed]}>
      {before}
      <Icon name="ArrowRight" size={12} color={theme.tokens.text.muted} />
      {after}
      <Text style={styles.path} numberOfLines={1} ellipsizeMode="middle">{path}</Text>
      <Text style={styles.pct}>{long ? changed : pct}</Text>
    </Pressable>
  );
}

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
  const pixels = thumbWidth(thumb);
  const before = useMemo(() => visualImageSource(server, name, pair, 'before', pixels), [server, name, pair, pixels]);
  const after = useMemo(() => visualImageSource(server, name, pair, 'after', pixels), [server, name, pair, pixels]);
  const pct = visualPercent(pair.changed);
  const ratio = pair.height / pair.width;
  return (
    <VisualPairRow before={<VisualThumb source={before} width={thumb} ratio={ratio} />}
      after={<VisualThumb source={after} width={thumb} ratio={ratio} />} path={visualPath(pair.url)}
      changed={m.visual_changed({ pct })} pct={pct} long={long} onPress={() => onPress(index)} />
  );
});

export const visualCardTitle = (count: number) => (count === 1 ? m.visual_card_title_one() : m.visual_card_title({ count }));

/** O cartão do fim do turno: o título abre a primeira tela, e as linhas vêm de `children`. `anchor` prende a dica do tour. */
export function VisualCardFrame({ title, onOpen, onDismiss, anchor, children }: {
  title: string;
  onOpen: () => void;
  onDismiss?: () => void;
  anchor?: { ref: (view: View | null) => void; onLayout: () => void };
  children: ReactNode;
}) {
  const { theme } = useUnistyles();
  return (
    <View ref={anchor?.ref} onLayout={anchor?.onLayout} collapsable={false} style={styles.card}>
      <View style={styles.headRow}>
        <Pressable onPress={onOpen} accessibilityRole="button" accessibilityLabel={title} accessibilityHint={m.visual_open()}
          style={({ pressed }) => [styles.head, pressed && styles.pressed]}>
          <Icon name="Columns2" size={15} color={theme.tokens.text.secondary} />
          <Text style={styles.title} numberOfLines={1}>{title}</Text>
          <Icon name="ChevronRight" size={15} color={theme.tokens.text.muted} />
        </Pressable>
        {onDismiss ? (
          <Pressable onPress={onDismiss} accessibilityRole="button" accessibilityLabel={m.visual_card_dismiss()}
            style={({ pressed }) => [styles.dismiss, pressed && styles.pressed]}>
            <Icon name="X" size={15} color={theme.tokens.text.muted} />
          </Pressable>
        ) : null}
      </View>
      {children}
    </View>
  );
}

/** Cartão no fim do turno: uma linha por tela comparada; tocar abre a comparação naquela tela. */
export const VisualTurnCard = memo(function VisualTurnCard({ pairs, serverId, sessionName, onOpen, onDismiss, tour = false }: {
  pairs: VisualPair[];
  serverId: string;
  sessionName: string;
  onOpen: (ids: string[], index: number) => void;
  onDismiss?: (ids: string[]) => void;
  /** Só o cartão mais novo leva a dica do tour. */
  tour?: boolean;
}) {
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  const anchor = useTourAnchor(tour ? 'visual-card' : null);
  const ids = useMemo(() => pairs.map((p) => p.id), [pairs]);
  const open = useCallback((index: number) => { haptic.selection(); onOpen(ids, index); }, [ids, onOpen]);
  const dismiss = useCallback(() => { haptic.selection(); onDismiss?.(ids); }, [ids, onDismiss]);
  if (!server) return null;
  return (
    <VisualCardFrame title={visualCardTitle(pairs.length)} onOpen={() => open(0)} onDismiss={onDismiss ? dismiss : undefined} anchor={anchor}>
      {pairs.map((pair, k) => (
        <VisualPairLine key={pair.id} pair={pair} server={server} name={sessionName} index={k} thumb={VISUAL_CARD_THUMB} onPress={open} />
      ))}
    </VisualCardFrame>
  );
});

const styles = StyleSheet.create((theme) => ({
  card: { gap: theme.base.space[1], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderWidth: 1,
    borderColor: theme.tokens.border.default, backgroundColor: superficie(theme) },
  headRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  head: { flex: 1, minWidth: 0, minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.sm },
  dismiss: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.sm },
  title: { flex: 1, ...theme.type.label, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  line: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.sm },
  pressed: { backgroundColor: theme.tokens.fillSubtle },
  thumb: { overflow: 'hidden', alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.xs, borderWidth: 1,
    borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.fillSubtle },
  path: { flex: 1, minWidth: 0, ...theme.type.mono, color: theme.tokens.text.muted },
  pct: { ...theme.type.meta, fontWeight: theme.base.weight.semibold, color: theme.tokens.status.warning, fontVariant: ['tabular-nums'] },
}));
