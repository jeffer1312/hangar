import { useEffect, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Linking, Pressable, Text, View } from 'react-native';
import { router } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { canAuthorize, getArchiveRecentForServer, nightGroups, nightKindLabel, nightPrLabel, rememberEntry, type NightChoice, type NightFinished, type NightGroup, type NightPr, type NightWaiting, type OnServer } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { superficie } from '../../theme/superficie';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { openSession } from '../worktrees/worktreeUi';
import { useServerLabel } from './NightParts';
import { nightClock } from './model';
import { actNight, nightActKey, nightErrorText, useNight } from './store';
import { useNightChange } from './useNightChange';

/** "sessão · máquina": a máquina só quando a noite passou por mais de uma. */
export function useNightPlace(many: boolean) {
  const label = useServerLabel();
  return (item: OnServer<{ session: string }>) => many
    ? `${item.session} · ${label(item.serverId)}` : item.session;
}

function NightPrLink({ pr }: { pr: NightPr }) {
  const { theme } = useUnistyles();
  const tone = pr.state === 'merged' || (pr.state === 'open' && pr.pipeline === 'success') ? theme.tokens.status.success
    : pr.state === 'open' && pr.pipeline === 'failed' ? theme.tokens.status.error : theme.tokens.text.secondary;
  return (
    <Pressable onPress={() => { Linking.openURL(pr.url).catch((error: unknown) => toast.erro(nightErrorText(error))); }} style={styles.pr} accessibilityRole="link">
      <Icon name="GitPullRequest" size={14} color={tone} />
      <Text style={[styles.prText, { color: tone }]}>{nightPrLabel(pr)}</Text>
    </Pressable>
  );
}

function Action({ label, onPress, disabled }: { label: string; onPress: () => void; disabled?: boolean }) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} disabled={disabled} style={styles.action} accessibilityRole="button" accessibilityLabel={label}>
      <View style={[styles.actionFace, { backgroundColor: theme.tokens.fillSubtle }]}>
        <Text style={[styles.actionText, { color: theme.tokens.text.primary }]}>{label}</Text>
      </View>
    </Pressable>
  );
}

export function NightCard({ children }: { children: ReactNode }) {
  const { theme } = useUnistyles();
  return <View style={[styles.card, { backgroundColor: superficie(theme, 0.8) }]}>{children}</View>;
}

/** Um pedido da sessão. O comando vem cortado numa linha; o toque o mostra inteiro antes de autorizar. */
function NightWaitingRow({ night, item, closed }: { night: string; item: OnServer<NightWaiting>; closed: boolean }) {
  const { theme } = useUnistyles();
  const [whole, setWhole] = useState(false);
  const act = useNight((s) => s.acts[nightActKey(item.serverId, night, item.id)]);
  const busy = act?.state === 'sending';
  const authorize = () => {
    void actNight(item.serverId, { action: 'authorize', id: night, item: item.id }).then((ok) => (ok ? haptic.success() : haptic.error()));
  };
  const label = nightKindLabel(item);
  const action = item.kind === 'merge' && !item.target ? m.night_do_merge() : m.night_authorize();
  const command = item.resolved || canAuthorize(item);
  return (
    <View style={styles.row}>
      <View style={styles.rowBody}>
        <Pressable onPress={() => setWhole(!whole)} disabled={!item.detail} accessibilityRole="button" accessibilityState={{ expanded: whole }}
          accessibilityLabel={[label, item.detail].filter(Boolean).join('. ')}>
          <Text style={[styles.ask, closed && { color: theme.tokens.text.secondary }]}>{label}</Text>
          {item.detail ? <Text style={command ? styles.command : styles.sub} numberOfLines={whole ? undefined : command ? 1 : 2}>{item.detail}</Text> : null}
        </Pressable>
        {item.pr ? <NightPrLink pr={item.pr} /> : null}
        {act?.state === 'failed' ? <Text style={styles.failed} accessibilityRole="alert">{act.error}</Text> : null}
      </View>
      {act?.state === 'done' ? <View style={styles.done} accessible accessibilityLiveRegion="polite">
        <Icon name="Check" size={16} color={theme.tokens.status.success} />
        <Text style={[styles.actionText, { color: theme.tokens.status.success }]}>{m.night_authorized()}</Text>
      </View> : canAuthorize(item) && !closed ? (
        <Pressable onPress={authorize} disabled={busy} style={styles.action} accessibilityRole="button" accessibilityLabel={`${action}: ${label}`} accessibilityState={{ busy, disabled: busy }}>
          <View style={styles.allow}>
            {busy ? <ActivityIndicator size="small" color={theme.tokens.accent.base} /> : <Text style={[styles.actionText, { color: theme.tokens.accent.base }]}>{action}</Text>}
          </View>
        </Pressable>
      ) : null}
    </View>
  );
}

/** A conversa guardada da sessão que fechou: a tela da sessão só diria que ela acabou. */
async function openClosed(serverId: string, session: string, at: number, wanted: () => boolean) {
  const server = useServers.getState().servers.find((item) => item.id === serverId);
  if (!server) { toast.erro(m.chat_servidor_removido()); return; }
  try {
    const named = (await getArchiveRecentForServer(server, 100)).filter((item) => item.name === session);
    if (!wanted()) return;
    // O nome pode ter sido usado de novo: vale a que parou mais perto do pedido.
    const away = (item: { mtime: number }) => Math.abs(item.mtime - at);
    const entry = named.filter((item) => !item.live).sort((a, b) => away(a) - away(b))[0];
    // Sem nenhuma parada naquela noite, ela foi retomada e vive com outra chave.
    const resumed = entry && away(entry) < 12 * 3600 ? undefined : named.find((item) => item.live);
    const row = resumed && useSessions.getState().byServerRecord[serverId]?.find((item) => item.jsonl?.includes(resumed.session_id));
    if (row) { openSession(serverId, row.name); return; }
    if (!entry) { toast.erro(m.night_conversation_missing()); return; }
    rememberEntry(serverId, entry);
    router.push(`/archive/${encodeURIComponent(serverId)}/${encodeURIComponent(entry.project)}/${encodeURIComponent(entry.session_id)}` as never);
  } catch (error) { if (wanted()) toast.erro(nightErrorText(error)); }
}

/** Abre a sessão ou, se ela fechou, a conversa guardada; o segundo toque espera a busca do primeiro. */
function useOpenNight(serverId: string, session: string, closed: boolean, at: number) {
  const [opening, setOpening] = useState(false);
  // Quem saiu do relatório durante a busca não é levado à conversa.
  const here = useRef(true);
  useEffect(() => { here.current = true; return () => { here.current = false; }; }, []);
  const open = () => {
    if (!closed) { openSession(serverId, session); return; }
    setOpening(true);
    void openClosed(serverId, session, at, () => here.current).finally(() => setOpening(false));
  };
  return { open, opening };
}

/** Uma sessão que espera: do que ela trata em cima, os pedidos dela embaixo. */
function NightWaitingGroup({ night, group, many }: { night: string; group: NightGroup; many: boolean }) {
  const { theme } = useUnistyles();
  const { serverId, session, closed, items } = group;
  const machine = useServerLabel()(serverId);
  const description = useSessions((s) => s.byServerRecord[serverId]?.find((row) => row.name === session)?.description);
  const { open, opening } = useOpenNight(serverId, session, closed, items[items.length - 1].at);
  const about = closed ? m.night_session_closed() : description;
  return (
    <View style={[styles.group, { backgroundColor: superficie(theme, 0.8) }]}>
      <Pressable onPress={open} disabled={opening} style={({ pressed }) => [styles.head, pressed && { opacity: 0.6 }]} accessibilityRole="button"
        accessibilityLabel={[session, many ? machine : '', about].filter(Boolean).join(', ')} accessibilityHint={closed ? undefined : m.night_open_session()} accessibilityState={{ busy: opening }}>
        <View style={styles.headBody}>
          <Text style={[styles.title, closed && { color: theme.tokens.text.secondary }]}>
            {session}{many ? <Text style={styles.machine}>{`  ${machine}`}</Text> : null}
          </Text>
          {about ? <Text style={styles.sub} numberOfLines={2}>{about}</Text> : null}
        </View>
        {opening ? <ActivityIndicator size="small" color={theme.tokens.text.muted} /> : <Icon name="ChevronRight" size={16} color={theme.tokens.text.muted} />}
      </Pressable>
      {items.map((item) => <NightWaitingRow key={item.id} night={night} item={item} closed={closed} />)}
    </View>
  );
}

/** O que ficou esperando, um cartão por sessão. */
export function NightWaitingGroups({ night, items, many }: { night: string; items: readonly OnServer<NightWaiting>[]; many: boolean }) {
  useEffect(() => useSessions.getState().retain(), []);
  return nightGroups(items).map((group) => <NightWaitingGroup key={`${group.serverId}\n${group.closed}\n${group.session}`} night={night} group={group} many={many} />);
}

/** Escolha feita sem o dono, com o Trocar. */
export function NightChoiceCard({ night, item, many }: { night: string; item: OnServer<NightChoice>; many: boolean }) {
  const place = useNightPlace(many);
  const { open, sheet } = useNightChange(item.serverId, night, item);
  return (
    <NightCard>
      <Text style={styles.sub}>{`${place(item)} · ${nightClock(item.at)}`}</Text>
      <Text style={styles.title}>{item.question}</Text>
      <Text style={styles.answer}>{item.changed_to ? m.night_note_changed({ answer: item.changed_to }) : item.answer ? m.night_followed({ answer: item.answer }) : m.night_decided()}</Text>
      <View style={styles.actions}><Action label={m.night_change()} onPress={open} /></View>
      {sheet}
    </NightCard>
  );
}

/** `endedAt`: o fim da noite, para achar a conversa da sessão que já fechou. */
export function NightFinishedCard({ item, many, endedAt }: { item: OnServer<NightFinished>; many: boolean; endedAt: number }) {
  const place = useNightPlace(many);
  const { open, opening } = useOpenNight(item.serverId, item.session, item.closed === true, endedAt);
  return (
    <NightCard>
      <Text style={styles.title}>{place(item)}</Text>
      {item.summary ? <Text style={styles.sub}>{item.summary}</Text> : null}
      {item.pr ? <NightPrLink pr={item.pr} /> : item.pr_unchecked ? <Text style={styles.failed}>{m.night_pr_unchecked()}</Text> : null}
      <View style={styles.actions}><Action label={item.closed ? m.night_see_conversation() : m.night_open_session()} onPress={open} disabled={opening} /></View>
    </NightCard>
  );
}

const styles = StyleSheet.create((theme) => ({
  card: { borderRadius: theme.base.radius.lg, borderCurve: 'continuous', borderWidth: 1, borderColor: theme.tokens.border.subtle,
    paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3], gap: theme.base.space[1] },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  sub: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  answer: { fontSize: theme.base.text.sm, color: theme.tokens.accent.base },
  failed: { fontSize: theme.base.text.xs, color: theme.tokens.status.warning },
  pr: { minHeight: 44, flexDirection: 'row', alignItems: 'center', alignSelf: 'flex-start', gap: theme.base.space[1.5] },
  prText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  action: { minHeight: 44, justifyContent: 'center' },
  actionFace: { minHeight: 34, minWidth: 72, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[4], alignItems: 'center', justifyContent: 'center' },
  actionText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  group: { borderRadius: theme.base.radius.lg, borderCurve: 'continuous', borderWidth: 1, borderColor: theme.tokens.border.subtle, overflow: 'hidden' },
  head: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingLeft: theme.base.space[4], paddingRight: theme.base.space[3], paddingVertical: theme.base.space[2] },
  headBody: { flex: 1, minWidth: 0 },
  machine: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.normal, color: theme.tokens.text.muted },
  row: { minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingLeft: theme.base.space[4], paddingRight: theme.base.space[2],
    borderTopWidth: 1, borderTopColor: theme.tokens.border.subtle },
  rowBody: { flex: 1, minWidth: 0, paddingVertical: theme.base.space[1.5] },
  ask: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary },
  command: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  allow: { minHeight: 32, minWidth: 72, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[3], alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.accent.dim },
  done: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingRight: theme.base.space[2] },
}));
