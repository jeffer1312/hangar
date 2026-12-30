import { useCallback, useContext, useEffect, useRef, useState } from 'react';
import { Platform } from 'react-native';
import { useIsFocused, useLocalSearchParams, useNavigation, useRoute, useRouter } from 'expo-router';
import type { NativeStackNavigationProp } from 'expo-router';
import { isSubagent } from '@hangar/core';
import { ChatBody } from '../../../../src/chat/ChatBody';
import { useViewing } from '../../../../src/chat/useViewing';
import { SessionsDrawer } from '../../../../src/features/sessions/SessionsDrawer';
import { ServerSheet } from '../../../../src/features/sessions/ServerSheet';
import { Screen } from '../../../../src/ui/Screen';
import { useTabletLandscape } from '../../../../src/features/tablet/layout';
import { useSessions } from '../../../../src/stores/sessions';
import { useTabletPrefs } from '../../../../src/stores/tabletPrefs';
import { READING_MAX } from '../../../../src/chat/conversationColumn';
import { WorkingMarkPaused } from '../../../../src/ui/WorkingMark';
import { countClosedChat } from '../../../../src/net/appMemory';
import { chatLeaving } from '../../../../src/net/listReturn';
import { backGestureStill, backGestureTransition } from '../../../../src/net/backGestureProbe';

export default function ChatScreen() {
  const router = useRouter();
  const focused = useIsFocused();
  const parentPaused = useContext(WorkingMarkPaused);
  const params = useLocalSearchParams<{ server: string; name: string; askFallback?: string }>();
  const serverId = Array.isArray(params.server) ? params.server[0] : (params.server ?? '');
  const name = Array.isArray(params.name) ? params.name[0] : (params.name ?? '');
  useViewing(serverId, name, focused);
  const [serversOpen, setServersOpen] = useState(false);
  const tablet = useTabletLandscape();
  const panelOpen = useTabletPrefs(s => s.panelOpen);
  const togglePanel = useTabletPrefs(s => s.togglePanel);
  const deepStack = useStackPosition() >= 2;
  const navigation = useNavigation<NativeStackNavigationProp<Record<string, object | undefined>>>();
  useEffect(() => navigation.addListener('beforeRemove', chatLeaving), [navigation]);
  useEffect(() => {
    const subs = [
      // No gesto a conversa ainda é a rota da frente; coberta por outra tela, já não é.
      navigation.addListener('transitionStart', ({ data }) => { if (data.closing && navigation.isFocused()) backGestureTransition('started'); }),
      navigation.addListener('gestureCancel', () => backGestureTransition('cancelled')),
      navigation.addListener('transitionEnd', ({ data }) => { if (data.closing) backGestureTransition('done'); }),
    ];
    return () => subs.forEach((off) => off());
  }, [navigation]);
  useEffect(() => { backGestureStill(); return backGestureStill; }, []);
  useEffect(() => countClosedChat, []);
  const { key } = useRoute();
  const parentNow = useSessions((s) => {
    const row = s.rows.find((r) => r.serverId === serverId && r.name === name);
    return row && (isSubagent(row) ? row.linked_by ?? null : null);
  });
  // Fechado com a conversa aberta, o subagente sai da lista e o voltar continua levando a quem o abriu.
  const opener = useRef<{ serverId: string; name: string; parent: string } | null>(null);
  if (parentNow !== undefined) opener.current = parentNow ? { serverId, name, parent: parentNow } : null;
  const onBack = useCallback(() => {
    const opened = opener.current;
    const parent = opened && opened.serverId === serverId && opened.name === name ? opened.parent : null;
    if (parent) {
      const routes = navigation.getState()?.routes ?? [];
      const below = routes[routes.findIndex((r) => r.key === key) - 1]?.params as { server?: string; name?: string } | undefined;
      // Aberto por aviso ou pela barra do tablet, a tela de baixo não é a conversa do pai.
      if (!below || below.server !== serverId || below.name !== parent) return router.replace(`/s/${serverId}/${encodeURIComponent(parent)}` as never);
    }
    if (router.canGoBack()) router.back();
    else router.replace('/');
  }, [router, navigation, key, serverId, name]);

  return (
    <WorkingMarkPaused.Provider value={parentPaused || !focused}>
    <Screen edges={[]}>
      <SessionsDrawer enabled={!tablet} locked={Platform.OS === 'ios'} onClose={() => router.dismissTo('/')} onOpenServers={() => setServersOpen(true)}>
        <ChatBody key={`${serverId}::${name}`} serverId={serverId} name={name}
                  header={tablet ? 'tablet' : 'phone'} panelOpen={panelOpen} onTogglePanel={togglePanel}
                  maxReading={tablet && !panelOpen ? READING_MAX : undefined}
                  askFallback={params.askFallback} onBack={onBack} deepStack={deepStack} />
      </SessionsDrawer>
      <ServerSheet open={serversOpen} onFechar={() => setServersOpen(false)} />
    </Screen>
    </WorkingMarkPaused.Provider>
  );
}

// Posição DESTA tela na pilha, não a do topo: folha empilhada sobre o chat não muda a dele. Só
// re-renderiza quando o número muda (o chat é pesado e fica montado sob as outras telas).
function useStackPosition(): number {
  const navigation = useNavigation();
  const { key } = useRoute();
  const read = useCallback(() => navigation.getState()?.routes.findIndex((r) => r.key === key) ?? 0, [navigation, key]);
  const [position, setPosition] = useState(read);
  useEffect(() => {
    setPosition(read());
    return navigation.addListener('state', () => setPosition(read()));
  }, [navigation, read]);
  return position;
}
