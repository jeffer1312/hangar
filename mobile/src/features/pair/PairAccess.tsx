import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { shallow } from 'zustand/shallow';
import {
  cancelPairAccessRequest, declinePairAccess, errorText, pairAccessNotices, pairExternals, requestPairAccess, setPairAccess,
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
import { openSession } from '../worktrees/worktreeUi';
import * as m from '../../paraglide/messages';

const useRow = (serverId: string, name: string) => useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name));
const serverOf = (serverId: string) => useServers.getState().servers.find((x) => x.id === serverId);
const levelText = (level: PairLevel) => (level === 'full' ? m.pair_level_full() : m.pair_level_view());
const pairRows = (rows: AggSession[]) => rows.filter((r) => r.outside || r.pair_externals || r.pair_external);

// Pares da sessão própria; a linha de fora nunca tem par dela.
function useOwnPairs(row: AggSession | undefined): PairExternal[] {
  const own = row && !row.outside ? row : null;
  const list = own?.pair_externals ?? null;
  const legacy = own?.pair_external ?? null;
  return useMemo(() => pairExternals({ pair_externals: list, pair_external: legacy }), [list, legacy]);
}

/** Uma ação do par por vez; a falha vira aviso. */
function usePairAction<K>() {
  const [busy, setBusy] = useState<K | null>(null);
  const run = async (key: K, task: () => Promise<void>) => {
    if (busy !== null) return;
    setBusy(key);
    try {
      await task();
    } catch (e) {
      toast.erro(m.pair_access_failed({ erro: errorText(e) }));
    } finally {
      setBusy(null);
    }
  };
  return { busy, run };
}

function announce(n: PairAccessNotice): void {
  if (n.kind === 'requested') {
    notify(m.pair_access_request_toast(), m.pair_access_request_title({ dono: n.owner }),
      { label: m.native_open(), onPress: () => openSession(n.serverId, n.name) });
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
    let rows = pairRows(useSessions.getState().rows);
    let snapshot: PairAccessSnapshot = pairAccessNotices(null, rows).snapshot;
    return useSessions.subscribe((state, prev) => {
      if (state.rows === prev.rows) return;
      const next = pairRows(state.rows);
      if (shallow(next, rows)) return;
      rows = next;
      const r = pairAccessNotices(snapshot, rows);
      snapshot = r.snapshot;
      r.notices.forEach(announce);
    });
  }, []);
  return null;
}

/** Sob o nome no cabeçalho do chat: o nível de cada par (dono, toque troca) ou de quem é a sessão de fora. */
export function PairAccessChips({ serverId, name }: { serverId: string; name: string }) {
  const { theme } = useUnistyles();
  const row = useRow(serverId, name);
  const pairs = useOwnPairs(row);
  const owner = row?.outside?.owner ?? null;
  const [alias, setAlias] = useState<string | null>(null);
  // A folha nasce no primeiro toque e fica montada para a animação de fechar.
  const [mounted, setMounted] = useState(false);
  const editing = pairs.find((p) => p.alias === alias) ?? null;
  const anchor = useTourAnchor(!owner && pairs.length > 0 ? 'pair-access' : null);

  if (owner) {
    const full = row?.guest_kind === 'share';
    return (
      <View style={styles.chips}>
        <Chip tone="accent" icon="Link">{m.pair_from_owner({ dono: owner })}</Chip>
        <Chip icon={full ? 'Pencil' : 'Eye'}>{levelText(full ? 'full' : 'view')}</Chip>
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
  const { busy, run } = usePairAction<PairLevel>();
  // Escolha aplicada que a lista ainda não trouxe: a folha não volta ao nível antigo nesse meio tempo.
  const [applied, setApplied] = useState<PairLevel | null>(null);
  const current = pair?.level ?? 'view';
  useEffect(() => setApplied(null), [current, pair?.alias]);
  const dono = pair?.owner ?? '';

  const choose = async (level: PairLevel) => {
    if (!pair || busy || level === (applied ?? current)) return;
    haptic.selection();
    await run(level, async () => {
      await setPairAccess(name, pair.alias, level, serverOf(serverId));
      setApplied(level);
    });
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
  const pairs = useOwnPairs(useRow(serverId, name));
  const { busy, run } = usePairAction<string>();
  const asking = pairs.filter((p) => p.requested);
  if (asking.length === 0) return null;

  const act = (p: PairExternal, allow: boolean) => run(p.alias, async () => {
    const server = serverOf(serverId);
    if (allow) await setPairAccess(name, p.alias, 'full', server);
    else await declinePairAccess(server, name, p.alias);
    haptic.success();
  });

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
  const row = useRow(serverId, name);
  const { busy: running, run } = usePairAction<true>();
  const owner = row?.outside?.owner ?? null;
  if (!owner) return <>{fallback}</>;
  const pending = row?.access_request === 'pending';
  // Recusado há pouco: o servidor segura um pedido novo por alguns minutos, então o cartão não oferece o botão.
  const declined = row?.access_request === 'declined';
  const busy = running !== null;

  const act = () => run(true, async () => {
    const server = serverOf(serverId);
    if (pending) await cancelPairAccessRequest(server, name);
    else await requestPairAccess(server, name);
    haptic.success();
  });

  return (
    <View style={[styles.card, { borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.8) }]}>
      <View style={styles.cardHead}>
        <Icon name={declined ? 'X' : pending ? 'Clock' : 'Eye'} size={18} color={theme.tokens.text.secondary} />
        <View style={styles.flex}>
          <Text style={[styles.cardTitle, { color: theme.tokens.text.primary }]}>
            {declined ? m.pair_access_declined({ dono: owner }) : pending ? m.pair_access_waiting_title({ dono: owner }) : m.pair_access_guest_title()}
          </Text>
          <Text style={[styles.hint, { color: theme.tokens.text.secondary }]}>
            {declined ? m.pair_access_declined_body() : pending ? m.pair_access_waiting_body({ dono: owner }) : m.pair_access_guest_body({ dono: owner })}
          </Text>
        </View>
      </View>
      {declined ? null : <Button label={pending ? m.pair_access_cancel() : m.pair_access_ask()} onPress={() => void act()} disabled={busy} primary={!pending} busy={busy} />}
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
