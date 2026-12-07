import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  cancelPairAccessRequest, declinePairAccess, errorText, pairExternals, requestPairAccess, setPairAccess,
  type AggSession, type PairExternal, type PairLevel,
} from '@hangar/core';
import { useSessions } from '../../stores/sessions';
import { useServers } from '../../stores/servers';
import { Chip } from '../../ui/Chip';
import { Icon } from '../../ui/Icon';
import { Sheet } from '../../ui/Sheet';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import { superficie } from '../../theme/superficie';
import { LevelChoice } from './PairInviteSheet';
import { PairButton, PairLevelChip, PairRequestCard, levelText, pairCardStyles as card } from './PairCards';
import { useTourAnchor } from '../tour/TourAnchor';
import * as m from '@hangar/core/src/paraglide/messages';

const useRow = (serverId: string, name: string) => useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name));
// Sem o servidor da linha, o pedido cairia no servidor ativo e mexeria na sessão de mesmo nome de lá.
const serverOf = (serverId: string) => {
  const server = useServers.getState().servers.find((x) => x.id === serverId);
  if (!server) throw new Error(m.native_connection_failed());
  return server;
};
// Dois pares podem ter o mesmo alias (mesma máquina, sessões diferentes).
const pairKey = (p: PairExternal) => `${p.alias}::${p.session}`;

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

/** Sob o nome no cabeçalho do chat: o nível de cada par (dono, toque troca) ou de quem é a sessão de fora. */
export function PairAccessChips({ serverId, name }: { serverId: string; name: string }) {
  const { theme } = useUnistyles();
  const row = useRow(serverId, name);
  const pairs = useOwnPairs(row);
  const owner = row?.outside?.owner ?? null;
  const [selected, setSelected] = useState<string | null>(null);
  // A folha nasce no primeiro toque e fica montada para a animação de fechar.
  const [mounted, setMounted] = useState(false);
  const editing = pairs.find((p) => pairKey(p) === selected) ?? null;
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
          <Pressable key={pairKey(p)} hitSlop={{ top: 10, bottom: 10 }} accessibilityRole="button"
            accessibilityLabel={m.pair_access_title({ dono: p.owner })} accessibilityValue={{ text: level }}
            onPress={() => { setMounted(true); setSelected(pairKey(p)); }}
            style={({ pressed }) => [styles.chipTap, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
            <PairLevelChip owner={p.owner} level={p.level} />
          </Pressable>
        );
      })}
      {mounted ? <PairAccessSheet open={editing !== null} serverId={serverId} name={name} pair={editing} onClose={() => setSelected(null)} /> : null}
    </View>
  );
}

function PairAccessSheet({ open, serverId, name, pair, onClose }: {
  open: boolean; serverId: string; name: string; pair: PairExternal | null; onClose: () => void;
}) {
  const { theme } = useUnistyles();
  const { busy, run } = usePairAction<{ key: string; level: PairLevel }>();
  const key = pair ? pairKey(pair) : null;
  const keyRef = useRef(key);
  keyRef.current = key;
  // Escolha aplicada que a lista ainda não trouxe: a folha não volta ao nível antigo nesse meio tempo.
  const [applied, setApplied] = useState<{ key: string; level: PairLevel } | null>(null);
  const current = pair?.level ?? 'view';
  useEffect(() => setApplied(null), [current, key]);
  const shown = applied?.key === key ? applied.level : null;
  const pending = busy?.key === key ? busy.level : null;
  const owner = pair?.owner ?? '';

  const choose = async (level: PairLevel) => {
    if (!pair || busy || level === (shown ?? current)) return;
    const target = pairKey(pair);
    haptic.selection();
    await run({ key: target, level }, async () => {
      await setPairAccess(name, pair.alias, level, serverOf(serverId));
      // A folha pode já mostrar outro par: a conclusão de uma escolha anterior não o marca.
      if (keyRef.current === target) setApplied({ key: target, level });
    });
  };

  return (
    <Sheet open={open} onDismiss={onClose}>
      <View style={styles.sheet}>
        <Text style={[styles.title, { color: theme.tokens.text.primary }]} accessibilityRole="header">{m.pair_access_title({ dono: owner })}</Text>
        <Text style={[styles.mono, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{name}</Text>
        <LevelChoice level={pending ?? shown ?? current} onChange={(l) => void choose(l)} opens={[name]} disabled={busy !== null} />
        {busy ? <ActivityIndicator color={theme.tokens.accent.base} accessibilityLabel={m.company_inbox_working()} /> : null}
        <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.pair_access_applies_now({ dono: owner })}</Text>
      </View>
    </Sheet>
  );
}

/** Acima da caixa de texto do dono: o par pediu acesso completo a esta sessão. */
export function PairAccessRequestBanner({ serverId, name }: { serverId: string; name: string }) {
  const pairs = useOwnPairs(useRow(serverId, name));
  const { busy, run } = usePairAction<string>();
  // O servidor decide por máquina (alias): um cartão por alias, mesmo com duas sessões dela pareadas.
  const asking = pairs.filter((p, i) => p.requested && pairs.findIndex((q) => q.requested && q.alias === p.alias) === i);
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
    <View style={[card.card, { borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.8) }]}>
      <View style={card.cardHead}>
        <Icon name={declined ? 'X' : pending ? 'Clock' : 'Eye'} size={18} color={theme.tokens.text.secondary} />
        <View style={card.flex}>
          <Text style={[card.cardTitle, { color: theme.tokens.text.primary }]}>
            {declined ? m.pair_access_declined({ dono: owner }) : pending ? m.pair_access_waiting_title({ dono: owner }) : m.pair_access_guest_title()}
          </Text>
          <Text style={[card.hint, { color: theme.tokens.text.secondary }]}>
            {declined ? m.pair_access_declined_body() : pending ? m.pair_access_waiting_body({ dono: owner }) : m.pair_access_guest_body({ dono: owner })}
          </Text>
        </View>
      </View>
      {declined ? null : <PairButton label={pending ? m.pair_access_cancel() : m.pair_access_ask()} onPress={() => void act()} disabled={busy} primary={!pending} busy={busy} />}
    </View>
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
}));
