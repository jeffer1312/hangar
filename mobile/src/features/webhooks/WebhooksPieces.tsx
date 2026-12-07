// Peças visuais puras de Webhooks: usadas na tela real e na animação da novidade.
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { INK } from '../../theme/scale';
import * as m from '@hangar/core/src/paraglide/messages';

export function statusColor(status: number | null | undefined, theme: ReturnType<typeof useUnistyles>['theme']) {
  if (!status) return theme.tokens.text.muted;
  if (status >= 200 && status < 300) return theme.tokens.status.success;
  if (status >= 400 && status < 500) return theme.tokens.status.warning;
  return theme.tokens.status.error;
}

export function WebhookCard({
  name,
  target,
  url,
  paused,
  requestCount,
  lastStatus,
  sessionName,
  onInspect,
  onCopy,
}: {
  name: string;
  target: string;
  url: string;
  paused: boolean;
  requestCount: number;
  lastStatus?: number | null;
  sessionName?: string | null;
  onInspect?: () => void;
  onCopy?: () => void;
}) {
  const { theme } = useUnistyles();
  const stateColor = paused ? theme.tokens.status.warning : theme.tokens.status.success;
  return (
    <View style={[styles.card, { borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.bg.elevated }]}>
      <View style={styles.rowBetween}>
        <View style={styles.titleWrap}>
          <View style={[styles.pill, { backgroundColor: `${stateColor}22` }]}>
            <Text style={[styles.pillText, { color: stateColor }]}>
              {paused ? m.webhooks_state_paused() : m.webhooks_state_active()}
            </Text>
          </View>
          <Text style={[styles.name, { color: theme.tokens.text.primary }]} numberOfLines={1}>{name}</Text>
        </View>
        <View style={styles.badges}>
          <Text style={[styles.meta, { color: theme.tokens.text.muted }]}>
            {m.webhooks_reqs_count({ n: String(requestCount) })}
          </Text>
          {lastStatus ? (
            <View style={[styles.pill, { backgroundColor: `${statusColor(lastStatus, theme)}22` }]}>
              <Text style={[styles.pillText, { color: statusColor(lastStatus, theme) }]}>{lastStatus}</Text>
            </View>
          ) : null}
        </View>
      </View>
      <Text style={[styles.mono, { color: theme.tokens.text.muted }]} numberOfLines={1}>{target}</Text>
      {sessionName ? (
        <Text style={[styles.meta, { color: theme.tokens.accent.base }]} numberOfLines={1}>
          {m.webhooks_session_chip({ name: sessionName })}
        </Text>
      ) : null}
      <View style={[styles.urlBox, { borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.fillSubtle }]}>
        <Text style={[styles.mono, { color: theme.tokens.text.secondary, flex: 1 }]} numberOfLines={1}>{url}</Text>
      </View>
      {(onCopy || onInspect) ? (
        <View style={styles.actions}>
          {onCopy ? (
            <Pressable onPress={onCopy} style={[styles.btn, { borderColor: theme.tokens.border.default }]} accessibilityRole="button">
              <Text style={[styles.btnText, { color: theme.tokens.text.primary }]}>{m.webhooks_copy_url()}</Text>
            </Pressable>
          ) : null}
          {onInspect ? (
            <Pressable onPress={onInspect} style={[styles.btn, { backgroundColor: theme.tokens.accent.base, borderColor: 'transparent' }]} accessibilityRole="button">
              <Text style={[styles.btnTextStrong, { color: INK.onAccent }]}>{m.webhooks_inspect()}</Text>
            </Pressable>
          ) : null}
        </View>
      ) : null}
    </View>
  );
}

export function WebhookRequestRow({
  method,
  subpath,
  status,
  durationMs,
  isReplay,
  onPress,
}: {
  method: string;
  subpath: string;
  status?: number | null;
  durationMs: number;
  isReplay?: boolean;
  onPress?: () => void;
}) {
  const { theme } = useUnistyles();
  const sColor = statusColor(status, theme);
  return (
    <Pressable
      onPress={onPress}
      disabled={!onPress}
      style={[styles.reqRow, { borderColor: theme.tokens.border.default }]}
      accessibilityRole={onPress ? 'button' : undefined}
    >
      <View style={styles.rowBetween}>
        <View style={styles.titleWrap}>
          <Text style={[styles.method, { color: theme.tokens.accent.base }]}>{method}</Text>
          <Text style={[styles.mono, { color: theme.tokens.text.primary, flex: 1 }]} numberOfLines={1}>{subpath}</Text>
        </View>
        <View style={styles.badges}>
          {isReplay ? (
            <View style={[styles.pill, { backgroundColor: theme.tokens.accent.dim }]}>
              <Text style={[styles.pillText, { color: theme.tokens.accent.base }]}>{m.webhooks_inspector_replay_badge()}</Text>
            </View>
          ) : null}
          <View style={[styles.pill, { backgroundColor: `${sColor}22` }]}>
            <Text style={[styles.pillText, { color: sColor }]}>{status ?? '---'}</Text>
          </View>
        </View>
      </View>
      <Text style={[styles.meta, { color: theme.tokens.text.muted }]}>{durationMs} ms</Text>
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  card: {
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    padding: theme.base.space[3],
    gap: theme.base.space[1.5],
  },
  rowBetween: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  titleWrap: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], flex: 1, minWidth: 0 },
  badges: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  pill: { borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5] },
  pillText: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, flexShrink: 1 },
  meta: { fontSize: theme.base.text.xs },
  mono: { fontSize: theme.base.text.xxs, fontFamily: theme.base.fontMono },
  method: { fontSize: theme.base.text.xxs, fontFamily: theme.base.fontMono, fontWeight: theme.base.weight.bold },
  urlBox: { borderWidth: 1, borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1.5], flexDirection: 'row', alignItems: 'center' },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2], paddingTop: theme.base.space[0.5] },
  btn: { borderWidth: 1, borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[1.5] },
  btnText: { fontSize: theme.base.text.xs },
  btnTextStrong: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  reqRow: { borderBottomWidth: 1, paddingVertical: theme.base.space[2], gap: theme.base.space[1] },
}));
