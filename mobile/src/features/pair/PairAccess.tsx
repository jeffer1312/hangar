import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { router } from 'expo-router';
import {
  cancelPairAccessRequest, declinePairAccess, pairAccessNotices, pairExternals, requestPairAccess, setPairAccess,
  type AggSession, type PairAccessNotice, type PairAccessSnapshot, type PairExternal, type PairLevel,
} from '@hangar/core';
import { useSessions } from '../../stores/sessions';
import { useServers } from '../../stores/servers';
import { Chip } from '../../ui/Chip';
import { Icon } from '../../ui/Icon';
import { Sheet } from '../../ui/Sheet';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import { notify } from '../../ui/notify';
import { superficie } from '../../theme/superficie';
import { LevelChoice } from './PairInviteSheet';
import { useTourAnchor } from '../tour/TourAnchor';
import * as m from '../../paraglide/messages';

const rowOf = (rows: AggSession[], serverId: string, name: string) => rows.find((r) => r.serverId === serverId && r.name === name);
const serverOf = (serverId: string) => useServers.getState().servers.find((x) => x.id === serverId);
const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));
const levelText = (level: PairLevel) => (level === 'full' ? m.pair_level_full() : m.pair_level_view());
const openChat = (serverId: string, name: string) =>
  router.push(`/s/${encodeURIComponent(serverId)}/${encodeURIComponent(name)}` as never);

// Pares da sessão própria; a linha de fora nunca tem par dela.
function useOwnPairs(serverId: string, name: string): PairExternal[] {
  const list = useSessions((s) => { const r = rowOf(s.rows, serverId, name); return r && !r.outside ? r.pair_externals ?? null : null; });
  const legacy = useSessions((s) => { const r = rowOf(s.rows, serverId, name); return r && !r.outside ? r.pair_external ?? null : null; });
  return useMemo(() => pairExternals({ pair_externals: list, pair_external: legacy }), [list, legacy]);
}

function announce(n: PairAccessNotice): void {
  if (n.kind === 'requested') {
    notify(m.pair_access_request_toast(), m.pair_access_request_title({ dono: n.owner }),
      { label: m.native_open(), onPress: () => openChat(n.serverId, n.name) });
  } else if (n.kind === 'granted') {
    toast.notice(m.pair_access_granted({ dono: n.owner }), m.pair_access_granted_body({ sessao: n.name }));
  } else if (n.kind === 'declined') {
    toast.notice(m.pair_access_declined({ dono: n.owner }), m.pair_access_declined_body());
  } else {
    toast.notice(m.pair_access_lowered({ dono: n.owner }), m.pair_access_lowered_body({ sessao: n.name }));
  }
}

/** Avisa as trocas de acesso do par em qualquer tela; a lista que chega primeiro só vira referência. */
export function PairAccessNotices() {
  useEffect(() => {
    let snapshot: PairAccessSnapshot = pairAccessNotices(null, useSessions.getState().rows).snapshot;
    return useSessions.subscribe((state, prev) => {
      if (state.rows === prev.rows) return;
      const r = pairAccessNotices(snapshot, state.rows);
      snapshot = r.snapshot;
      r.notices.forEach(announce);
    });
  }, []);
  return null;
}

/** Sob o nome no cabeçalho do chat: o nível de cada par (dono, toque troca) ou de quem é a sessão de fora. */
export function PairAccessChips({ serverId, name }: { serverId: string; name: string }) {
  const { theme } = useUnistyles();
  const pairs = useOwnPairs(serverId, name);
  const owner = useSessions((s) => rowOf(s.rows, serverId, name)?.outside?.owner ?? null);
  const guestKind = useSessions((s) => rowOf(s.rows, serverId, name)?.guest_kind ?? null);
  const [alias, setAlias] = useState<string | null>(null);
  // A folha nasce no primeiro toque e fica montada para a animação de fechar.
  const [mounted, setMounted] = useState(false);
  const editing = pairs.find((p) => p.alias === alias) ?? null;
  const anchor = useTourAnchor(!owner && pairs.length > 0 ? 'pair-access' : null);

  if (owner) {
    const full = guestKind === 'share';
    return (
      <View style={styles.chips}>
        <Chip tone="accent" icon="Link">{m.pair_from_owner({ dono: owner })}</Chip>
        <Chip icon={full ? 'Pencil' : 'Eye'}>{full ? m.pair_level_full() : m.pair_level_view()}</Chip>
      </View>
    );
  }
  if (pairs.length === 0) return null;
  return (
    <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false} style={styles.chips}>
      {pairs.map((p) => {
        const level = levelText(p.level);
        return (
          <Pressable key={`${p.alias}::${p.session}`} hitSlop={{ top: 10, bottom: 10 }} accessibilityRole="button"
            accessibilityLabel={m.pair_access_title({ dono: p.owner })} accessibilityValue={{ text: level }}
            onPress={() => { setMounted(true); setAlias(p.alias); }}
            style={({ pressed }) => [styles.chipTap, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
            <PairLevelChip owner={p.owner} level={p.level} />
          </Pressable>
        );
      })}
      {mounted ? <PairAccessSheet open={editing !== null} serverId={serverId} name={name} pair={editing} onClose={() => setAlias(null)} /> : null}
    </View>
  );
}

function PairAccessSheet({ open, serverId, name, pair, onClose }: {
  open: boolean; serverId: string; name: string; pair: PairExternal | null; onClose: () => void;
}) {
  const { theme } = useUnistyles();
  const [busy, setBusy] = useState<PairLevel | null>(null);
  // Escolha aplicada que a lista ainda não trouxe: a folha não volta ao nível antigo nesse meio tempo.
  const [applied, setApplied] = useState<PairLevel | null>(null);
  const current = pair?.level ?? 'view';
  useEffect(() => setApplied(null), [current]);
  const dono = pair?.owner ?? '';

  const choose = async (level: PairLevel) => {
    if (!pair || busy || level === (applied ?? current)) return;
    haptic.selection();
    setBusy(level);
    try {
      await setPairAccess(name, pair.alias, level, serverOf(serverId));
      setApplied(level);
    } catch (e) {
      toast.erro(m.pair_access_failed({ erro: errorText(e) }));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Sheet open={open} onDismiss={onClose}>
      <View style={styles.sheet}>
        <Text style={[styles.title, { color: theme.tokens.text.primary }]} accessibilityRole="header">{m.pair_access_title({ dono })}</Text>
        <Text style={[styles.mono, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{name}</Text>
        <LevelChoice level={busy ?? applied ?? current} onChange={(l) => void choose(l)} opens={[name]} disabled={busy !== null} />
        {busy ? <ActivityIndicator color={theme.tokens.accent.base} accessibilityLabel={m.company_inbox_working()} /> : null}
        <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.pair_access_applies_now({ dono })}</Text>
      </View>
    </Sheet>
  );
}

/** Acima da caixa de texto do dono: o par pediu acesso completo a esta sessão. */
export function PairAccessRequestBanner({ serverId, name }: { serverId: string; name: string }) {
  const pairs = useOwnPairs(serverId, name);
  const [busy, setBusy] = useState<string | null>(null);
  const asking = pairs.filter((p) => p.requested);
  if (asking.length === 0) return null;

  const act = async (p: PairExternal, allow: boolean) => {
    if (busy) return;
    setBusy(p.alias);
    try {
      const server = serverOf(serverId);
      if (allow) await setPairAccess(name, p.alias, 'full', server);
      else await declinePairAccess(server, name, p.alias);
      haptic.success();
    } catch (e) {
      toast.erro(m.pair_access_failed({ erro: errorText(e) }));
    } finally {
      setBusy(null);
    }
  };

  return (
    <>
      {asking.map((p) => (
        <PairRequestCard key={p.alias} owner={p.owner} name={name} disabled={busy !== null} busy={busy === p.alias}
          onDecline={() => void act(p, false)} onAllow={() => void act(p, true)} />
      ))}
    </>
  );
}

/** Selo do par no cabeçalho: o mesmo na conversa e na animação da novidade. */
export function PairLevelChip({ owner, level }: { owner: string; level: PairLevel }) {
  return <Chip tone="accent" icon="Link">{`${owner} · ${levelText(level)}`}</Chip>;
}

/** Cartão do pedido de acesso completo: o mesmo acima da caixa de texto e na animação da novidade. */
export function PairRequestCard({ owner, name, disabled, busy, onDecline, onAllow }: {
  owner: string; name: string; disabled: boolean; busy: boolean; onDecline: () => void; onAllow: () => void;
}) {
  const { theme } = useUnistyles();
  return (
    <View style={[styles.card, { borderColor: theme.tokens.accent.base, backgroundColor: superficie(theme, 0.8) }]} accessibilityRole="alert">
      <View style={styles.cardHead}>
        <Icon name="KeyRound" size={18} color={theme.tokens.accent.base} />
        <View style={styles.flex}>
          <Text style={[styles.cardTitle, { color: theme.tokens.text.primary }]}>{m.pair_access_request_title({ dono: owner })}</Text>
          <Text style={[styles.hint, { color: theme.tokens.text.secondary }]}>{m.pair_access_request_body({ sessao: name })}</Text>
        </View>
      </View>
      <View style={styles.buttons}>
        <Button label={m.pair_access_decline()} onPress={onDecline} disabled={disabled} />
        <Button label={m.pair_access_allow()} onPress={onAllow} disabled={disabled} primary busy={busy} />
      </View>
    </View>
  );
}

/** No lugar da caixa de texto de quem só vê a sessão de fora: pedir ou cancelar o acesso completo. */
export function PairGuestCard({ serverId, name, fallback }: { serverId: string; name: string; fallback: ReactNode }) {
  const { theme } = useUnistyles();
  const owner = useSessions((s) => rowOf(s.rows, serverId, name)?.outside?.owner ?? null);
  const request = useSessions((s) => rowOf(s.rows, serverId, name)?.access_request ?? null);
  const [busy, setBusy] = useState(false);
  if (!owner) return <>{fallback}</>;
  const pending = request === 'pending';

  const act = async () => {
    if (busy) return;
    setBusy(true);
    try {
      const server = serverOf(serverId);
      if (pending) await cancelPairAccessRequest(server, name);
      else await requestPairAccess(server, name);
      haptic.success();
    } catch (e) {
      toast.erro(m.pair_access_failed({ erro: errorText(e) }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <View style={[styles.card, { borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.8) }]}>
      <View style={styles.cardHead}>
        <Icon name={pending ? 'Clock' : 'Eye'} size={18} color={theme.tokens.text.secondary} />
        <View style={styles.flex}>
          <Text style={[styles.cardTitle, { color: theme.tokens.text.primary }]}>
            {pending ? m.pair_access_waiting_title({ dono: owner }) : m.pair_access_guest_title()}
          </Text>
          <Text style={[styles.hint, { color: theme.tokens.text.secondary }]}>
            {pending ? m.pair_access_waiting_body({ dono: owner }) : m.pair_access_guest_body({ dono: owner })}
          </Text>
        </View>
      </View>
      <Button label={pending ? m.pair_access_cancel() : m.pair_access_ask()} onPress={() => void act()} disabled={busy} primary={!pending} busy={busy} />
    </View>
  );
}

function Button({ label, onPress, disabled, primary = false, busy = false }: {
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
  // Mesmo recuo da descrição: começa na coluna do nome.
  chips: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[1], paddingLeft: theme.base.space[1] + 30 + theme.base.space[2] },
  chipTap: { minHeight: 24, justifyContent: 'center', borderRadius: theme.base.radius.full },
  sheet: { padding: theme.base.space[4], gap: theme.base.space[3] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  mono: { fontSize: theme.base.text.xs, fontFamily: theme.base.fontMono },
  hint: { fontSize: theme.base.text.xs },
  card: { marginHorizontal: theme.base.space[2], marginBottom: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  cardHead: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2] },
  cardTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  flex: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  buttons: { flexDirection: 'row', gap: theme.base.space[2] },
  button: { flex: 1, minHeight: 44, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  buttonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
}));
