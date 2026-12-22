import { useState, type ReactNode } from 'react';
import { ActivityIndicator, Linking, Pressable, Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { canAuthorize, nightKindLabel, nightPrLabel, type NightChoice, type NightFinished, type NightPr, type NightWaiting, type OnServer } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { superficie } from '../../theme/superficie';
import { useServers } from '../../stores/servers';
import { NightChangeSheet } from './NightChangeSheet';
import { nightClock } from './model';
import { actNight, nightActKey, nightErrorText, useNight } from './store';

export const openNightSession = (router: ReturnType<typeof useRouter>, item: OnServer<{ session: string }>) =>
  router.push(`/s/${encodeURIComponent(item.serverId)}/${encodeURIComponent(item.session)}` as never);

/** "sessão · máquina": a máquina só quando a noite passou por mais de uma. */
export function useNightPlace(many: boolean) {
  const servers = useServers((s) => s.servers);
  return (item: OnServer<{ session: string }>) => many
    ? `${item.session} · ${servers.find((server) => server.id === item.serverId)?.label ?? item.serverId}` : item.session;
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

function Action({ label, onPress, primary, busy }: { label: string; onPress: () => void; primary?: boolean; busy?: boolean }) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} disabled={busy} style={styles.action} accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ busy: !!busy, disabled: !!busy }}>
      <View style={[styles.actionFace, { backgroundColor: primary ? theme.tokens.accent.base : theme.tokens.fillSubtle }]}>
        {busy ? <ActivityIndicator size="small" color={primary ? theme.ink.onAccent : theme.tokens.text.primary} />
          : <Text style={[styles.actionText, { color: primary ? theme.ink.onAccent : theme.tokens.text.primary }]}>{label}</Text>}
      </View>
    </Pressable>
  );
}

export function NightCard({ children }: { children: ReactNode }) {
  const { theme } = useUnistyles();
  return <View style={[styles.card, { backgroundColor: superficie(theme, 0.8) }]}>{children}</View>;
}

/** Algo que ficou esperando: autorizar onde dá, ou abrir a sessão para responder lá. */
export function NightWaitingCard({ night, item, many }: { night: string; item: OnServer<NightWaiting>; many: boolean }) {
  const { theme } = useUnistyles();
  const router = useRouter();
  const place = useNightPlace(many);
  const act = useNight((s) => s.acts[nightActKey(item.serverId, item.id)]);
  const authorize = () => {
    void actNight(item.serverId, { action: 'authorize', id: night, item: item.id }).then((ok) => (ok ? haptic.success() : haptic.error()));
  };
  const authorized = act?.state === 'done';
  return (
    <NightCard>
      <Text style={styles.title}>{nightKindLabel(item)}</Text>
      <Text style={styles.sub}>{[place(item), item.detail].filter(Boolean).join(' · ')}</Text>
      {item.pr ? <NightPrLink pr={item.pr} /> : null}
      {act?.state === 'failed' ? <Text style={styles.failed} accessibilityRole="alert">{act.error}</Text> : null}
      <View style={styles.actions}>
        {authorized ? <View style={styles.done} accessible accessibilityLiveRegion="polite">
          <Icon name="Check" size={16} color={theme.tokens.status.success} />
          <Text style={[styles.actionText, { color: theme.tokens.status.success }]}>{m.night_authorized()}</Text>
        </View> : canAuthorize(item) ? <Action primary busy={act?.state === 'sending'} label={item.kind === 'merge' ? m.night_do_merge() : m.night_authorize()} onPress={authorize} /> : null}
        <Action label={m.night_open_session()} onPress={() => openNightSession(router, item)} />
      </View>
    </NightCard>
  );
}

/** Escolha feita sem o dono, com o Trocar. */
export function NightChoiceCard({ night, item, many }: { night: string; item: OnServer<NightChoice>; many: boolean }) {
  const place = useNightPlace(many);
  const act = useNight((s) => s.acts[nightActKey(item.serverId, item.id)]);
  // A folha só monta na primeira abertura; depois fica, para o conteúdo descer junto com ela.
  const [sheet, setSheet] = useState<'never' | 'open' | 'closed'>('never');
  const send = (answer: string) => {
    void actNight(item.serverId, { action: 'change', id: night, item: item.id, answer }).then((ok) => {
      if (ok) { haptic.success(); setSheet('closed'); } else haptic.error();
    });
  };
  return (
    <NightCard>
      <Text style={styles.sub}>{`${place(item)} · ${nightClock(item.at)}`}</Text>
      <Text style={styles.title}>{item.question}</Text>
      <Text style={styles.answer}>{item.changed_to ? m.night_note_changed({ answer: item.changed_to }) : item.answer ? m.night_followed({ answer: item.answer }) : m.night_decided()}</Text>
      <View style={styles.actions}><Action label={m.night_change()} onPress={() => setSheet('open')} /></View>
      {sheet !== 'never' ? <NightChangeSheet open={sheet === 'open'} question={item.question} options={item.options} answer={item.answer} changedTo={item.changed_to}
        busy={act?.state === 'sending'} error={act?.state === 'failed' ? act.error : null} onSend={send} onClose={() => setSheet('closed')} /> : null}
    </NightCard>
  );
}

export function NightFinishedCard({ item, many }: { item: OnServer<NightFinished>; many: boolean }) {
  const router = useRouter();
  const place = useNightPlace(many);
  return (
    <NightCard>
      <Text style={styles.title}>{place(item)}</Text>
      {item.summary ? <Text style={styles.sub}>{item.summary}</Text> : null}
      {item.pr ? <NightPrLink pr={item.pr} /> : null}
      <View style={styles.actions}><Action label={m.night_open_session()} onPress={() => openNightSession(router, item)} /></View>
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
  done: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingRight: theme.base.space[2] },
}));
