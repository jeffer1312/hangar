import type { ReactNode } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { GestureDetector, type PanGesture } from 'react-native-gesture-handler';
import Animated from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { Button, Tap, usePalette } from './AssistantPageParts';
import * as m from '@hangar/core/src/paraglide/messages';

/** Uma peça: o título com a conta, as linhas e o estado da leitura. */
export interface PieceContent {
  id: string; title: string; rows: readonly ReactNode[];
  /** A leitura ainda não trouxe nada; com `error`, falhou. */
  ready: boolean; error: string; onRetry: () => void;
  empty: string;
  /** A saída da peça vazia. */
  action?: { label: string; onPress: () => void };
  /** Sem a conta no título. */
  uncounted?: boolean;
}

/** `gesture`: pega a peça, só pelo título: segurar no conteúdo continua selecionando texto. */
export function PieceCard({ piece, menu, gesture }: { piece: PieceContent; menu?: ReactNode; gesture?: PanGesture }) {
  const p = usePalette();
  const { title, rows, ready, error, onRetry, empty, action, uncounted } = piece;
  const head = <View style={styles.grip} collapsable={false}>
    <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">
      {title}{rows.length && !uncounted ? <Text style={[styles.count, { color: p.sub }]}>{`  ${rows.length}`}</Text> : null}
    </Text>
  </View>;
  return <Animated.View style={[styles.card, { backgroundColor: p.s1, borderColor: p.line2, transitionProperty: ['backgroundColor', 'borderColor'], transitionDuration: 300 }]}>
    <View style={styles.head}>
      {gesture ? <GestureDetector gesture={gesture}>{head}</GestureDetector> : head}
      {menu}
    </View>
    {rows}
    {error ? <View style={styles.state}>
      <Text selectable accessibilityRole="alert" style={[styles.text, { color: p.danger }]}>{error}</Text>
      <View style={styles.retry}><Button label={m.assistant_retry()} a11yLabel={`${m.assistant_retry()} ${title}`} onPress={onRetry} /></View>
    </View> : !ready ? <View style={[styles.state, styles.loading]}><ActivityIndicator color={p.sub} /><Text style={[styles.text, { color: p.sub }]}>{m.assistant_loading()}</Text></View>
      : rows.length ? null : <View style={styles.state}>
        <Text style={[styles.text, { color: p.sub }]}>{empty}</Text>
        {action ? <View style={styles.retry}><Button kind="primary" label={action.label} onPress={action.onPress} /></View> : null}
      </View>}
  </Animated.View>;
}

/** A linha que só abre o que ela diz. */
export function PlainRow({ first, title, tag, body, action, onPress }: { first: boolean; title: string; tag?: string; body: string; action: string; onPress: () => void }) {
  const p = usePalette();
  return <View style={[styles.row, first ? null : { borderTopWidth: 1, borderTopColor: p.line }]}>
    <Pressable onPress={onPress} hitSlop={6} style={styles.rowTexts} accessibilityRole="button" accessibilityLabel={[title, tag, body].filter(Boolean).join(', ')}>
      <Text style={[styles.rowTitle, { color: p.ink }]} numberOfLines={2}>{title}{tag ? <Text style={[styles.rowTag, { color: p.sub }]}>{`  ${tag}`}</Text> : null}</Text>
      {body ? <Text style={[styles.text, { color: p.sub }]} numberOfLines={3}>{body}</Text> : null}
    </Pressable>
    <Button kind="primary" label={action} a11yLabel={`${action} ${title}`} onPress={onPress} />
  </View>;
}

/** Um compromisso: a hora em cima e o nome embaixo. Só se lê. */
export function AgendaRow({ first, time, title }: { first: boolean; time: string; title: string }) {
  const p = usePalette();
  return <View accessible accessibilityLabel={`${time}, ${title}`} style={[styles.row, first ? null : { borderTopWidth: 1, borderTopColor: p.line }]}>
    <View style={styles.rowTexts}>
      <Text style={[styles.rowTitle, styles.rowTime, { color: p.ink }]}>{time}</Text>
      <Text style={[styles.text, { color: p.sub }]} numberOfLines={3}>{title}</Text>
    </View>
  </View>;
}

/** A fala do Assistente. Com `onPress`, abre a conversa. */
export function Balloon({ text, onPress }: { text: string; onPress?: () => void }) {
  const p = usePalette();
  const bubble = <Animated.View style={[styles.balloon, { backgroundColor: p.s1, borderColor: p.line2, transitionProperty: ['backgroundColor', 'borderColor'], transitionDuration: 300 }]}>
    <Text style={[styles.balloonText, { color: p.ink }]} numberOfLines={8} accessibilityLiveRegion="polite">{text}</Text>
  </Animated.View>;
  return onPress ? <Tap onPress={onPress} label={text} hint={m.assistant_board_talk_hint()} scale={0.97}>{bubble}</Tap> : bubble;
}

/** Um aviso da aparência com a saída dele, na base opaca das peças: atrás dele pode haver qualquer cor ou imagem. */
export function LookNotice({ text, failed, action, a11yLabel, onPress }: { text?: string; failed?: boolean; action: string; a11yLabel?: string; onPress: () => void }) {
  const p = usePalette();
  return <View style={[styles.notice, { backgroundColor: p.s1, borderColor: p.line2 }]}>
    {text ? <Text selectable accessibilityRole="alert" style={[styles.text, { color: failed ? p.danger : p.ink }]}>{text}</Text> : null}
    <Button label={action} a11yLabel={a11yLabel} onPress={onPress} />
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  card: { borderWidth: 1, borderRadius: theme.base.radius.lg, paddingBottom: theme.base.space[1],
    shadowColor: '#000', shadowOpacity: 0.2, shadowRadius: 15, shadowOffset: { width: 0, height: 10 } },
  head: { flexDirection: 'row', alignItems: 'center', minHeight: 44 },
  grip: { flex: 1, alignSelf: 'stretch', justifyContent: 'center', paddingLeft: theme.base.space[3] },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  count: { fontWeight: theme.base.weight.normal, fontVariant: ['tabular-nums'] },
  state: { paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[3], gap: theme.base.space[2] },
  loading: { flexDirection: 'row', alignItems: 'center' },
  retry: { flexDirection: 'row' },
  text: { fontSize: theme.base.text.xs },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[3] },
  rowTexts: { flex: 1, minWidth: 0, minHeight: 32, justifyContent: 'center', gap: theme.base.space[0.5] },
  rowTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  rowTime: { fontVariant: ['tabular-nums'] },
  rowTag: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.normal },
  balloon: { borderWidth: 1, borderRadius: theme.base.radius.lg, paddingVertical: theme.base.space[3], paddingHorizontal: theme.base.space[4], minHeight: 44,
    shadowColor: '#000', shadowOpacity: 0.2, shadowRadius: 15, shadowOffset: { width: 0, height: 10 } },
  balloonText: { ...theme.type.label },
  notice: { alignItems: 'flex-start', gap: theme.base.space[2], padding: theme.base.space[3], marginBottom: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.lg },
}));
