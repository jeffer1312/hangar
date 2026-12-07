import { useCallback, useEffect, useMemo, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, Switch, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { errorText, setVisualSession } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { VisualPairLine } from './VisualCard';
import { LazyVisualCompareSheet } from './LazyCompareSheet';
import { applyVisualListing, reloadVisual, useVisual, type VisualEntry } from './store';
import * as m from '@hangar/core/src/paraglide/messages';

/** Há o que mostrar na aba Revisão: algum par já tirado nesta sessão. */
export const hasVisualPairs = (entry: VisualEntry) => (entry.listing?.pairs.length ?? 0) > 0;

/**
 * Seção "Telas" da aba Revisão: o interruptor desta conversa e os pares do mais novo para o mais antigo.
 * `entry` vem de quem já lê (o painel decide a aba com ele); sem ele, a seção lê sozinha. `divided`: o fio em
 * cima separa da revisão do conector; sozinha na aba, sem ele.
 */
export function VisualReviewSection({ serverId, name, entry, divided = true }: {
  serverId: string; name: string; entry?: VisualEntry; divided?: boolean;
}) {
  const own = useVisual(serverId, name, !entry);
  const { listing, error, loading } = entry ?? own;
  const { theme } = useUnistyles();
  const server = useServers((s) => s.servers.find((x) => x.id === serverId && !x.invite) ?? null);
  const [saving, setSaving] = useState(false);
  // O id, não a posição: par novo entra no topo e empurraria a folha para outra tela.
  const [openId, setOpenId] = useState<string | null>(null);
  const pairs = listing?.pairs;
  const ids = useMemo(() => pairs?.map((p) => p.id) ?? [], [pairs]);
  const open = openId === null ? -1 : ids.indexOf(openId);
  const openAt = useCallback((index: number) => { haptic.selection(); setOpenId(ids[index] ?? null); }, [ids]);
  const step = useCallback((index: number) => setOpenId(ids[index] ?? null), [ids]);
  const close = useCallback(() => setOpenId(null), []);
  useEffect(() => { if (openId !== null && open < 0) setOpenId(null); }, [openId, open]);

  // Rota só do dono: convidado não tem o que mostrar aqui.
  if (!server) return null;

  const toggle = (value: boolean) => {
    if (saving) return;
    haptic.selection();
    setSaving(true);
    // Desligar grava a escolha; ligar volta ao padrão, que é ligado (como no desktop).
    setVisualSession(server, name, value ? null : false)
      .then((next) => applyVisualListing(serverId, name, next),
        (e: unknown) => toast.erro(errorText(e)))
      .finally(() => setSaving(false));
  };
  const retry = () => { haptic.selection(); reloadVisual(serverId, name); };

  let body: ReactNode;
  if (!listing && loading) body = <ActivityIndicator color={theme.tokens.text.muted} accessibilityLabel={m.comum_carregando()} />;
  else if (!listing && error) {
    body = (
      <View style={styles.feedback}>
        <Text style={styles.error} accessibilityRole="alert">{m.visual_load_error({ msg: error })}</Text>
        <Pressable onPress={retry} style={styles.retry} accessibilityRole="button" accessibilityLabel={m.native_retry()}>
          <Icon name="RotateCw" size={14} color={theme.tokens.accent.base} />
          <Text style={styles.retryText}>{m.native_retry()}</Text>
        </Pressable>
      </View>
    );
  } else if (!listing) return null;
  else if (!listing.enabled) body = <Text style={styles.muted}>{m.visual_off()}</Text>;
  else if (!listing.pairs.length) body = <Text style={styles.muted}>{m.visual_empty()}</Text>;
  else {
    body = listing.pairs.map((pair, k) => (
      <VisualPairLine key={pair.id} pair={pair} server={server} name={name} index={k} thumb={92} long onPress={openAt} />
    ));
  }

  return (
    <View style={[styles.section, divided && styles.divided]}>
      <View style={styles.head}>
        <Text style={styles.title} accessibilityRole="header">
          {`${m.visual_section().toUpperCase()}${listing?.pairs.length ? ` · ${listing.pairs.length}` : ''}`}
        </Text>
        {listing ? (
          <View style={styles.switchRow}>
            <Text style={styles.switchLabel} numberOfLines={2}>{m.visual_switch()}</Text>
            <Switch value={listing.enabled} disabled={saving} onValueChange={toggle}
              accessibilityLabel={m.visual_switch()} accessibilityHint={m.visual_switch_hint()} />
          </View>
        ) : null}
      </View>
      {body}
      {open >= 0 ? <LazyVisualCompareSheet serverId={serverId} name={name} ids={ids} index={open} onIndex={step} onClose={close} /> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  section: { gap: theme.base.space[2] },
  divided: { paddingTop: theme.base.space[3], borderTopWidth: 1, borderTopColor: theme.tokens.border.subtle },
  head: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  title: { flexShrink: 0, ...theme.type.caption, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.muted, letterSpacing: 0.5 },
  switchRow: { flex: 1, minWidth: 0, flexDirection: 'row', alignItems: 'center', justifyContent: 'flex-end', gap: theme.base.space[2] },
  switchLabel: { flexShrink: 1, ...theme.type.meta, color: theme.tokens.text.secondary, textAlign: 'right' },
  muted: { ...theme.type.meta, color: theme.tokens.text.muted },
  feedback: { gap: theme.base.space[2], alignItems: 'flex-start' },
  error: { ...theme.type.meta, color: theme.tokens.status.error },
  retry: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  retryText: { ...theme.type.control, color: theme.tokens.accent.base },
}));
