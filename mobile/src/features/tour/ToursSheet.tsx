import { ScrollView, Switch, View } from 'react-native';
import { useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet } from 'react-native-unistyles';
import { mobileAreaSteps, mobileOverviewSteps, mobileTourOutcome, tourTipsOff, type MobileTourId, type TourHomeMode } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { PageHeader } from '../config/PageHeader';
import { SectionCard } from '../config/SectionCard';
import { SettingsRow } from '../config/SettingsRow';
import { useSessions } from '../../stores/sessions';
import { recentSessions } from '../sessions/drawerMenu';
import { useTourScope } from './TourHost';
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

/**
 * Os textos das linhas com o que o app tem agora. `sessions` conta o que a tela inicial desenha (decide os passos);
 * `listed`: há sessão na lista. Sem ela, os tours de área ficam apagados com o motivo.
 */
export function tourEntries(sessions: number, home: TourHomeMode, seen: boolean, listed: boolean): TourEntry[] {
  const none = listed ? null : m.native_tours_need_session();
  const overview = stepsText(mobileOverviewSteps(sessions, home).length);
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
  const { count, home } = useTourScope();
  const seen = useTour((s) => mobileTourOutcome(s.progress) !== null);
  const tipsOn = useTour((s) => !tourTipsOff(s.progress));
  // A mesma escolha do tour da Conversa: sem ela, não há conversa para abrir.
  const listed = useSessions((s) => recentSessions(s.rows, 1).length > 0);

  const open = (id: MobileTourId) => {
    // O tour da conversa abre a conversa mais recente: as peças dele moram lá.
    const [latest] = recentSessions(useSessions.getState().rows, 1);
    if (id === 'conversation' && !latest) return;
    if (id === 'overview') replayTour();
    else startAreaTour(id, count, home);
    router.navigate('/' as never);
    if (id === 'conversation') router.push(`/s/${encodeURIComponent(latest.serverId)}/${encodeURIComponent(latest.name)}` as never);
  };

  return <ScrollView contentContainerStyle={[styles.page, { paddingBottom: insets.bottom + 24 }]}>
    <PageHeader title={m.native_tours_menu_title()} subtitle={m.mobile_tours_intro()} />
    <ToursList entries={tourEntries(count, home, seen, listed)} tipsOn={tipsOn} onOpen={open} onTips={(on) => setTipsOff(!on)} />
  </ScrollView>;
}

const styles = StyleSheet.create((theme) => ({
  page: { padding: theme.base.space[4], gap: theme.base.space[3] },
  off: { opacity: 0.45 },
}));
