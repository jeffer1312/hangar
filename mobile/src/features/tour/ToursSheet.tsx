import { ScrollView, Switch, Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet } from 'react-native-unistyles';
import { mobileAreaSteps, mobileTourOutcome, planMobileTour, tourTipsOff, type AggSession, type MobileTourId, type TourHomeMode } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { SectionCard } from '../config/SectionCard';
import { SettingsRow } from '../config/SettingsRow';
import { useSettingsColors } from '../config/colors';
import { useSessions } from '../../stores/sessions';
import { useAparencia } from '../../stores/aparencia';
import { useTabletLandscape } from '../tablet/layout';
import { replayTour, setTipsOff, startAreaTour, useTour } from './store';

export type TourEntry = { id: MobileTourId; title: string; detail: string; reason: string | null };

const stepsText = (n: number) => (n === 1 ? m.native_tours_step() : m.native_tours_steps({ n }));

/** As linhas da folha Tours: a folha de verdade e a miniatura da novidade. */
export function ToursList({ entries, tipsOn, onOpen, onTips }: {
  entries: TourEntry[]; tipsOn: boolean; onOpen: (id: MobileTourId) => void; onTips: (on: boolean) => void;
}) {
  return <>
    <SectionCard>
      {entries.map((entry) => <View key={entry.id} style={entry.reason ? styles.off : null}>
        <SettingsRow title={entry.title} description={entry.reason ?? entry.detail} onPress={entry.reason ? undefined : () => onOpen(entry.id)} />
      </View>)}
    </SectionCard>
    <SectionCard>
      <SettingsRow title={m.native_tour_tips_show()} description={m.mobile_tours_tips_desc()}
        right={<Switch accessibilityLabel={m.native_tour_tips_show()} value={tipsOn} onValueChange={onTips} />} />
    </SectionCard>
  </>;
}

/** Os textos das linhas com o que o app tem agora: sem sessão, os tours de área ficam apagados com o motivo. */
export function tourEntries(sessions: number, home: TourHomeMode, seen: boolean): TourEntry[] {
  const none = sessions === 0 ? m.native_tours_need_session() : null;
  const overview = stepsText(planMobileTour(sessions, home).steps.length);
  return [
    { id: 'overview', title: m.native_tours_overview(), detail: seen ? `${overview} · ${m.native_tours_seen()}` : overview, reason: null },
    { id: 'list', title: m.native_tours_list(), detail: stepsText(mobileAreaSteps('list', sessions, home).length), reason: none },
    { id: 'conversation', title: m.native_tours_conversation(),
      detail: `${stepsText(mobileAreaSteps('conversation', sessions, home).length)} · ${m.mobile_tours_opens_last()}`, reason: none },
  ];
}

export function ToursSheet() {
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const c = useSettingsColors();
  const sessions = useSessions((s) => s.rows.filter((r) => r.state !== 'dead').length);
  const tablet = useTabletLandscape();
  const homeScreen = useAparencia((s) => s.homeScreen);
  const home: TourHomeMode = tablet ? 'newConversation' : homeScreen;
  const seen = useTour((s) => mobileTourOutcome(s.progress) !== null);
  const tipsOn = useTour((s) => !tourTipsOff(s.progress));

  const open = (id: MobileTourId) => {
    if (id === 'overview') replayTour();
    else startAreaTour(id, sessions, home);
    router.navigate('/' as never);
    if (id !== 'conversation') return;
    // O tour da conversa abre a conversa mais recente: as peças dele moram lá.
    const latest = useSessions.getState().rows.filter((r) => r.state !== 'dead')
      .reduce<AggSession | null>((best, r) => (!best || (r.last_activity ?? 0) > (best.last_activity ?? 0) ? r : best), null);
    if (latest) router.push(`/s/${encodeURIComponent(latest.serverId)}/${encodeURIComponent(latest.name)}` as never);
  };

  return <ScrollView contentContainerStyle={[styles.page, { paddingBottom: insets.bottom + 24 }]}>
    <Text style={[styles.title, { color: c.text }]} accessibilityRole="header">{m.native_tours_menu_title()}</Text>
    <Text style={[styles.intro, { color: c.muted }]}>{m.mobile_tours_intro()}</Text>
    <ToursList entries={tourEntries(sessions, home, seen)} tipsOn={tipsOn} onOpen={open} onTips={(on) => setTipsOff(!on)} />
  </ScrollView>;
}

const styles = StyleSheet.create((theme) => ({
  page: { padding: theme.base.space[4], gap: theme.base.space[3] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  intro: { fontSize: theme.base.text.sm, lineHeight: 20 },
  off: { opacity: 0.45 },
}));
