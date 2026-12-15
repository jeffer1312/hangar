import { ScrollView } from 'react-native';
import { useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet } from 'react-native-unistyles';
import { mobileTourOutcome, tourTipsOff, type MobileTourId } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { PageHeader } from '../config/PageHeader';
import { TutorialLink } from '../tutorials/TutorialLink';
import { useSessions } from '../../stores/sessions';
import { recentSessions } from '../sessions/drawerMenu';
import { useTourScope } from './TourHost';
import { ToursList, tourEntries } from './ToursList';
import { replayTour, setTipsOff, startAreaTour, useTour } from './store';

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
    <TutorialLink topic="tutorials" />
    <ToursList entries={tourEntries(count, home, seen, listed)} tipsOn={tipsOn} onOpen={open} onTips={(on) => setTipsOff(!on)} />
  </ScrollView>;
}

const styles = StyleSheet.create((theme) => ({
  page: { padding: theme.base.space[4], gap: theme.base.space[3] },
}));
