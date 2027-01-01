import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  cancelPairAccessRequest, checkExternalPairs, declinePairAccess, distinctPeople, errorText, pairChipGroups, pairExternals, pairShownName, personName,
  requestPairAccess, setPairAccess, type AggSession, type PairExternal, type PairLevel,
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
import { PairButton, PairDownCard, PairDownChip, PairLevelChip, PairPeopleChip, PairRequestCard, levelText, pairCardStyles as card } from './PairCards';
import { PairPersonPhoto } from './PairPersonPhoto';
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
function usePairAction<K>(failed: (erro: string) => string = (erro) => m.pair_access_failed({ erro })) {
  const [busy, setBusy] = useState<K | null>(null);
  const run = async (key: K, task: () => Promise<void>) => {
    if (busy !== null) return;
    setBusy(key);
    try {
      await task();
    } catch (e) {
      toast.erro(failed(errorText(e)));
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
  const owner = row?.outside ? pairShownName(row.outside) : null;
  const [selected, setSelected] = useState<string | null>(null);
  // Várias pessoas da empresa: a mesma folha abre primeiro na lista delas.
  const [listing, setListing] = useState(false);
  // A folha nasce no primeiro toque e fica montada para a animação de fechar.
  const [mounted, setMounted] = useState(false);
  const editing = pairs.find((p) => pairKey(p) === selected) ?? null;
  const groups = useMemo(() => pairChipGroups(pairs), [pairs]);
  const anchor = useTourAnchor(!owner && pairs.length > 0 ? 'pair-access' : null);
  // Abaixo de duas pessoas a lista some dos grupos: a folha aberta nela fecha na hora, sem desenhar a lista vazia.
  const peopleCount = groups.people.length;
  const showingPeople = listing && peopleCount >= 2;
  useEffect(() => { if (listing && peopleCount < 2) setListing(false); }, [listing, peopleCount]);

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
  const people = distinctPeople(groups.people);
  const peopleLabel = people.length === 1 ? personName(people[0]) : m.pair_people_count({ n: String(people.length) });
  return (
    <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false} style={styles.chips}>
      {groups.people.length > 0 ? (
        <Pressable hitSlop={{ top: 10, bottom: 10 }} accessibilityRole="button" accessibilityLabel={m.pair_people_title()}
          accessibilityValue={{ text: peopleLabel }} onPress={() => { setMounted(true); setListing(true); }}
          style={({ pressed }) => [styles.chipTap, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
          <PairPeopleChip label={peopleLabel}
            photos={people.slice(0, 3).map((person) => <PairPersonPhoto key={person.account} serverId={serverId} person={person} size={14} />)} />
        </Pressable>
      ) : null}
      {groups.single.map((p) => {
        const level = levelText(p.level);
        return (
          <Pressable key={pairKey(p)} hitSlop={{ top: 10, bottom: 10 }} accessibilityRole="button"
            accessibilityLabel={m.pair_access_title({ dono: pairShownName(p) })} accessibilityValue={{ text: p.down ? m.pair_down_badge() : level }}
            onPress={() => { setMounted(true); setSelected(pairKey(p)); }}
            style={({ pressed }) => [styles.chipTap, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
            {p.down ? <PairDownChip owner={pairShownName(p)} /> : <PairLevelChip owner={pairShownName(p)} level={p.level}
              photo={p.person ? <PairPersonPhoto serverId={serverId} person={p.person} size={14} /> : undefined} />}
          </Pressable>
        );
      })}
      {mounted ? (
        <PairAccessSheet open={editing !== null || showingPeople} serverId={serverId} name={name} pair={editing}
          people={showingPeople ? groups.people : null} onPick={(p) => setSelected(pairKey(p))}
          onClose={() => { setSelected(null); setListing(false); }} />
      ) : null}
    </View>
  );
}

function PairAccessSheet({ open, serverId, name, pair: livePair, people: livePeople, onPick, onClose }: {
  open: boolean; serverId: string; name: string; pair: PairExternal | null;
  /** Lista das pessoas, mostrada até uma ser escolhida. */
  people: PairExternal[] | null; onPick: (p: PairExternal) => void; onClose: () => void;
}) {
  const { theme } = useUnistyles();
  // Fechando, o pai já zerou a escolha: a folha segue com o último conteúdo até sumir, sem trocar de tela na animação.
  const lastShown = useRef({ pair: livePair, people: livePeople });
  if (open) lastShown.current = { pair: livePair, people: livePeople };
  const { pair, people } = lastShown.current;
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
  const owner = pair ? pairShownName(pair) : '';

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

  if (!pair && people) {
    return (
      <Sheet open={open} sizes={['auto', 'large']} onDismiss={onClose} scrollable>
        <ScrollView contentContainerStyle={styles.sheet}>
          <Text style={[styles.title, { color: theme.tokens.text.primary }]} accessibilityRole="header">{m.pair_people_title()}</Text>
          {people.map((p) => (
            <Pressable key={pairKey(p)} accessibilityRole="button" accessibilityLabel={m.pair_access_title({ dono: pairShownName(p) })}
              accessibilityValue={{ text: levelText(p.level) }} onPress={() => { haptic.selection(); onPick(p); }}
              style={({ pressed }) => [styles.person, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
              {p.person ? <PairPersonPhoto serverId={serverId} person={p.person} size={32} /> : null}
              <View style={styles.personText}>
                <Text style={[styles.personName, { color: theme.tokens.text.primary }]} numberOfLines={1}>{pairShownName(p)}</Text>
                <Text style={[styles.mono, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{`${p.session} · ${levelText(p.level)}`}</Text>
              </View>
              <Icon name="ChevronRight" size={16} color={theme.tokens.text.muted} />
            </Pressable>
          ))}
        </ScrollView>
      </Sheet>
    );
  }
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

/** O par desta conversa cuja máquina não abre, com a máquina própria que o tem: da sessão própria ou da linha de fora. */
function useDownPair(row: AggSession | undefined): { serverId: string; pair: PairExternal } | null {
  const outside = row?.outside ?? null;
  const local = useRow(outside?.localServerId ?? '', outside?.localSession ?? '');
  const own = useOwnPairs(outside ? local : row);
  const serverId = outside?.localServerId ?? row?.serverId;
  const pair = own.find((p) => p.down && (!outside || (p.alias === outside.alias && p.session === row?.name)));
  return pair && serverId ? { serverId, pair } : null;
}

function PairDownBanner({ found }: { found: { serverId: string; pair: PairExternal } }) {
  const { busy, run } = usePairAction<true>((erro) => m.pair_down_check_failed({ erro }));
  return (
    <PairDownCard owner={pairShownName(found.pair)} down={found.pair.down ?? ''} busy={busy !== null}
      onRetry={() => void run(true, async () => { haptic.selection(); await checkExternalPairs(serverOf(found.serverId)); })} />
  );
}

/** Acima da caixa de texto do dono: o par fora do ar e o par que pediu acesso completo a esta sessão. */
export function PairAccessRequestBanner({ serverId, name }: { serverId: string; name: string }) {
  const row = useRow(serverId, name);
  const pairs = useOwnPairs(row);
  const down = useDownPair(row);
  const { busy, run } = usePairAction<string>();
  // O servidor decide por máquina (alias): um cartão por alias, mesmo com duas sessões dela pareadas.
  const asking = pairs.filter((p, i) => p.requested && pairs.findIndex((q) => q.requested && q.alias === p.alias) === i);
  if (asking.length === 0 && !down) return null;

  const act = (p: PairExternal, allow: boolean) => run(p.alias, async () => {
    const server = serverOf(serverId);
    if (allow) await setPairAccess(name, p.alias, 'full', server);
    else await declinePairAccess(server, name, p.alias);
    haptic.success();
  });

  return (
    <>
      {down ? <PairDownBanner found={down} /> : null}
      {asking.map((p) => (
        <PairRequestCard key={p.alias} owner={pairShownName(p)} name={name} disabled={busy !== null} busy={busy === p.alias}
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
  const down = useDownPair(row);
  const owner = row?.outside ? pairShownName(row.outside) : null;
  if (!owner) return <>{fallback}</>;
  // O pedido iria à máquina que não abre: falharia.
  if (down) return <PairDownBanner found={down} />;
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
  person: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 44, paddingVertical: theme.base.space[1], borderRadius: theme.base.radius.md },
  personText: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  personName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
}));
