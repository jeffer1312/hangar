import { useEffect, useState, type ReactNode } from 'react';
import { ActivityIndicator, Linking, Pressable, Text, View } from 'react-native';
import { router } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { canAuthorize, getArchiveRecentForServer, nightGroups, nightKindLabel, nightPrLabel, rememberEntry, type NightChoice, type NightFinished, type NightPr, type NightWaiting, type OnServer, type ServerBucket } from '@hangar/core';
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

function Action({ label, onPress }: { label: string; onPress: () => void }) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} style={styles.action} accessibilityRole="button" accessibilityLabel={label}>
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
async function openClosed(serverId: string, session: string) {
  const server = useServers.getState().servers.find((item) => item.id === serverId);
  if (!server) { toast.erro(m.chat_servidor_removido()); return; }
  try {
    // Da mais nova para a mais antiga.
    const entry = (await getArchiveRecentForServer(server, 100)).find((item) => !item.live && item.name === session);
    if (!entry) { toast.erro(m.night_conversation_missing()); return; }
    rememberEntry(serverId, entry);
    router.push(`/archive/${encodeURIComponent(serverId)}/${encodeURIComponent(entry.project)}/${encodeURIComponent(entry.session_id)}` as never);
  } catch (error) { toast.erro(nightErrorText(error)); }
}

/** Só a lista em dia prova que a sessão fechou. */
function sessionClosed(byServer: readonly ServerBucket[], serverId: string, session: string) {
  const bucket = byServer.find((item) => item.server.id === serverId);
  return !!bucket?.loaded && !bucket.error && !bucket.sessions.some((row) => row.name === session);
}

/** O que ficou esperando, um cartão por sessão: do que ela trata em cima, os pedidos dela embaixo. */
export function NightWaitingGroups({ night, items, many }: { night: string; items: readonly OnServer<NightWaiting>[]; many: boolean }) {
  const { theme } = useUnistyles();
  const label = useServerLabel();
  const byServer = useSessions((s) => s.byServer);
  const [opening, setOpening] = useState(false);
  useEffect(() => useSessions.getState().retain(), []);
  return nightGroups(items, (serverId, session) => sessionClosed(byServer, serverId, session)).map(({ serverId, session, closed, items: asks }) => {
    const about = closed ? m.night_session_closed()
      : byServer.find((item) => item.server.id === serverId)?.sessions.find((row) => row.name === session)?.description;
    const open = () => {
      if (!closed) { openSession(serverId, session); return; }
      setOpening(true);
      void openClosed(serverId, session).finally(() => setOpening(false));
    };
    return (
      <View key={`${serverId}\n${session}`} style={[styles.group, { backgroundColor: superficie(theme, 0.8) }]}>
        <Pressable onPress={open} disabled={opening} style={({ pressed }) => [styles.head, pressed && { opacity: 0.6 }]} accessibilityRole="button"
          accessibilityLabel={[session, many ? label(serverId) : '', about].filter(Boolean).join(', ')} accessibilityHint={closed ? undefined : m.night_open_session()}>
          <View style={styles.headBody}>
            <Text style={[styles.title, closed && { color: theme.tokens.text.secondary }]}>
              {session}{many ? <Text style={styles.machine}>{`  ${label(serverId)}`}</Text> : null}
            </Text>
            {about ? <Text style={styles.sub} numberOfLines={2}>{about}</Text> : null}
          </View>
          <Icon name="ChevronRight" size={16} color={theme.tokens.text.muted} />
        </Pressable>
        {asks.map((item) => <NightWaitingRow key={item.id} night={night} item={item} closed={closed} />)}
      </View>
    );
  });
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

export function NightFinishedCard({ item, many }: { item: OnServer<NightFinished>; many: boolean }) {
  const place = useNightPlace(many);
  const open = () => {
    if (sessionClosed(useSessions.getState().byServer, item.serverId, item.session)) void openClosed(item.serverId, item.session);
    else openSession(item.serverId, item.session);
  };
  return (
    <NightCard>
      <Text style={styles.title}>{place(item)}</Text>
      {item.summary ? <Text style={styles.sub}>{item.summary}</Text> : null}
      {item.pr ? <NightPrLink pr={item.pr} /> : item.pr_unchecked ? <Text style={styles.failed}>{m.night_pr_unchecked()}</Text> : null}
      <View style={styles.actions}><Action label={m.night_open_session()} onPress={open} /></View>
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
