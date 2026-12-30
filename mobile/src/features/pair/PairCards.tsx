import type { ReactNode } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { pairDownText, type PairLevel } from '@hangar/core';
import { Chip } from '../../ui/Chip';
import { Icon, type IconName } from '../../ui/Icon';
import { superficie } from '../../theme/superficie';
import * as m from '@hangar/core/src/paraglide/messages';

// Só peças de tela, sem loja nem módulo nativo: a animação da novidade importa daqui sem puxar a conversa.

export const levelText = (level: PairLevel) => (level === 'full' ? m.pair_level_full() : m.pair_level_view());

/** Selo do par no cabeçalho: o mesmo na conversa e na animação da novidade. */
export function PairLevelChip({ owner, level, photo }: { owner: string; level: PairLevel; photo?: ReactNode }) {
  return <Chip tone="accent" icon="Link" leading={photo}>{`${owner} · ${levelText(level)}`}</Chip>;
}

/** No lugar do selo de nível enquanto a máquina dele não abre. */
export function PairDownChip({ owner }: { owner: string }) {
  return <Chip tone="warning" icon="WifiOff">{`${owner} · ${m.pair_down_badge()}`}</Chip>;
}

/** Selo de várias pessoas da empresa no mesmo cabeçalho: as fotos lado a lado e quantas são. */
export function PairPeopleChip({ photos, label }: { photos: ReactNode[]; label: string }) {
  const faces = (
    <View style={styles.faces}>
      {photos.map((photo, i) => <View key={i} style={i > 0 ? styles.faceOverlap : null}>{photo}</View>)}
    </View>
  );
  return <Chip tone="accent" leading={faces}>{label}</Chip>;
}

function PairNoticeCard({ icon, color, title, body, children }: { icon: IconName; color: string; title: string; body: string; children: ReactNode }) {
  const { theme } = useUnistyles();
  return (
    <View style={[styles.card, { borderColor: color, backgroundColor: superficie(theme, 0.8) }]} accessibilityRole="alert">
      <View style={styles.cardHead}>
        <Icon name={icon} size={18} color={color} />
        <View style={styles.flex}>
          <Text style={[styles.cardTitle, { color: theme.tokens.text.primary }]}>{title}</Text>
          <Text style={[styles.hint, { color: theme.tokens.text.secondary }]}>{body}</Text>
        </View>
      </View>
      <View style={styles.buttons}>{children}</View>
    </View>
  );
}

/** Cartão do pedido de acesso completo: o mesmo acima da caixa de texto e na animação da novidade. */
export function PairRequestCard({ owner, name, disabled, busy, onDecline, onAllow }: {
  owner: string; name: string; disabled: boolean; busy: boolean; onDecline: () => void; onAllow: () => void;
}) {
  const { theme } = useUnistyles();
  return (
    <PairNoticeCard icon="KeyRound" color={theme.tokens.accent.base} title={m.pair_access_request_title({ dono: owner })} body={m.pair_access_request_body({ sessao: name })}>
      <PairButton label={m.pair_access_decline()} onPress={onDecline} disabled={disabled} />
      <PairButton label={m.pair_access_allow()} onPress={onAllow} disabled={disabled} primary busy={busy} />
    </PairNoticeCard>
  );
}

/** Cartão do par cuja máquina não abre daqui: o motivo e o "Tentar agora". */
export function PairDownCard({ owner, down, busy, onRetry }: { owner: string; down: string; busy: boolean; onRetry: () => void }) {
  const { theme } = useUnistyles();
  return (
    <PairNoticeCard icon="WifiOff" color={theme.tokens.status.warning} title={m.pair_down_title({ dono: owner })} body={pairDownText(down)}>
      <PairButton label={m.pair_down_retry()} onPress={onRetry} disabled={busy} busy={busy} />
    </PairNoticeCard>
  );
}

export function PairButton({ label, onPress, disabled, primary = false, busy = false }: {
  label: string; onPress: () => void; disabled: boolean; primary?: boolean; busy?: boolean;
}) {
  const { theme } = useUnistyles();
  const color = primary ? theme.tokens.text.inverse : theme.tokens.text.primary;
  return (
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled, busy }}
      style={[styles.button, primary ? { backgroundColor: theme.tokens.accent.base } : { borderWidth: 1, borderColor: theme.tokens.border.default },
        disabled && !busy && { opacity: 0.5 }]}>
      {busy ? <ActivityIndicator color={color} /> : <Text style={[styles.buttonText, { color }]}>{label}</Text>}
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  hint: { fontSize: theme.base.text.xs },
  faces: { flexDirection: 'row', alignItems: 'center' },
  faceOverlap: { marginLeft: -4 },
  card: { marginHorizontal: theme.base.space[2], marginBottom: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  cardHead: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2] },
  cardTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  flex: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  buttons: { flexDirection: 'row', gap: theme.base.space[2] },
  button: { flex: 1, minHeight: 44, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  buttonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
}));

export { styles as pairCardStyles };
