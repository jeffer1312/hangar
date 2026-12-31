import { useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { isFallenSession, ownUpdatableServers } from '@hangar/core';
import { BackHandler, Keyboard, PanResponder, Platform, Pressable as NativePressable, ScrollView, Text, View } from 'react-native';
import { MenuView, type NativeActionEvent } from '@react-native-menu/menu';
import { Pressable } from 'react-native-gesture-handler';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useFocusEffect, useIsFocused, useLocalSearchParams, useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import type { DrawerLayoutMethods } from 'react-native-gesture-handler/ReanimatedDrawerLayout';
import { Screen } from '../src/ui/Screen';
import { useTabletLandscape } from '../src/features/tablet/layout';
import { WorkingMarkPaused } from '../src/ui/WorkingMark';
import { Icon } from '../src/ui/Icon';
import { EdgeButton } from '../src/ui/EdgeButton';
import { SessionsDrawer } from '../src/features/sessions/SessionsDrawer';
import { SessionList } from '../src/features/sessions/SessionList';
import { ServerSheet } from '../src/features/sessions/ServerSheet';
import { CreateSessionSheet } from '../src/features/create/CreateSessionSheet';
import * as m from '@hangar/core/src/paraglide/messages';
import { LiveVoiceChatButton } from '../src/features/voice/LiveVoiceChatButton';
import { HealthIcon } from '../src/features/status/HealthIcon';
import { AssistantButton } from '../src/features/assistant/AssistantButton';
import { CompanyInvitesButton } from '../src/features/company/CompanyInvitesBanner';
import { useTourAnchor } from '../src/features/tour/TourAnchor';
import { reportTourAction } from '../src/features/tour/anchors';
import { useServers } from '../src/stores/servers';
import { useSessions } from '../src/stores/sessions';
import { listedRows } from '../src/features/bench/listedSessions';
import { useAparencia, type HomeScreen } from '../src/stores/aparencia';
import { hasDemo } from '../src/net/demo';
import { listFocused } from '../src/net/listReturn';
import { useRestartHold } from '../src/net/restartHold';
import { InstallSteps } from '../src/features/demo/InstallScreen';

export default function Index() {
  const router = useRouter();
  const focused = useIsFocused();
  const parentPaused = useContext(WorkingMarkPaused);
  const tablet = useTabletLandscape();
  const params = useLocalSearchParams<{ compose?: string | string[]; hidden?: string | string[] }>();
  const compose = Array.isArray(params.compose) ? params.compose[0] : params.compose;
  // "Ver sessões ocultas" da página Sessões: a lista precisa estar à vista, com a seção já aberta.
  const hidden = Array.isArray(params.hidden) ? params.hidden[0] : params.hidden;
  const activeId = useServers((s) => s.activeId);
  const count = useSessions((s) => listedRows(s.rows).filter((row) => row.state !== 'dead' || isFallenSession(row)).length);
  // O contador lê a lista também com a gaveta fechada e a tela de nova conversa à frente.
  useEffect(() => useSessions.getState().retain(), []);
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const drawer = useRef<DrawerLayoutMethods>(null);
  const [chosenMode, setMode] = useState<HomeScreen>(() => useAparencia.getState().homeScreen);
  const [focusRequest, setFocusRequest] = useState(() => chosenMode === 'newConversation' ? 1 : 0);
  // A demonstração não cria conversa: a inicial fica na lista e as portas da nova conversa abrem Instalar.
  const demo = useServers((s) => hasDemo(s.servers));
  const mode = demo ? 'sessions' : chosenMode;
  const [serversOpen, setServersOpen] = useState(false);
  // A nova conversa divide a rota com a lista; no tablet ela está sempre à vista.
  useRestartHold(tablet || mode !== 'sessions' || serversOpen);
  const closeDrawer = useCallback(() => drawer.current?.closeDrawer(), []);
  const showSessions = useCallback(() => { Keyboard.dismiss(); setMode('sessions'); }, []);
  const openConversation = useCallback((focus: boolean) => {
    if (demo) { router.push('/install' as never); return; }
    setMode('newConversation');
    if (focus) setFocusRequest((request) => request + 1);
  }, [demo, router]);
  // O keyboardDismissMode da gaveta só age no arrasto; pelo botão o campo seguiria focado atrás dela.
  const openDrawer = () => { Keyboard.dismiss(); drawer.current?.openDrawer(); };

  useFocusEffect(useCallback(() => {
    if (compose !== '1') return;
    // Antes de abrir: com Instalar à frente, os parâmetros seriam os dela.
    router.setParams({ compose: undefined });
    openConversation(true);
  }, [compose, openConversation, router]));

  useFocusEffect(useCallback(() => {
    if (hidden !== '1') return;
    showSessions();
    router.setParams({ hidden: undefined });
  }, [hidden, showSessions, router]));

  useFocusEffect(useCallback(() => {
    if (tablet || Platform.OS !== 'android') return;
    const sub = BackHandler.addEventListener('hardwareBackPress', () => {
      if (mode !== 'newConversation') return false;
      showSessions();
      return true;
    });
    return () => sub.remove();
  }, [tablet, mode, showSessions]));

  useEffect(() => { if (focused) listFocused(); }, [focused]);

  // Só o cabeçalho inicia o gesto: lista, campo e controles de uso conservam os seus movimentos.
  const swipe = useMemo(() => PanResponder.create({
    onMoveShouldSetPanResponder: (_event, gesture) => mode === 'newConversation' && gesture.dy > 12 && gesture.dy > Math.abs(gesture.dx) * 2,
    onPanResponderRelease: (_event, gesture) => { if (gesture.dy > 40) showSessions(); },
  }), [mode, showSessions]);

  // Com o chat por cima ou o app em segundo plano, as marcas desta tela param.
  return (
    <WorkingMarkPaused.Provider value={parentPaused || !focused}>
    <Screen edges={[]}>
      <SessionsDrawer ref={drawer} home enabled={!tablet} openOnBack={mode === 'sessions'} onClose={closeDrawer} onOpenServers={() => setServersOpen(true)}>
        {!tablet ? <View style={styles.bar} {...swipe.panHandlers}>
          <EdgeButton onPress={mode === 'newConversation' ? showSessions : openDrawer} style={styles.sessions} containerStyle={styles.sessionsShrink}
            accessibilityLabel={m.native_sessions()} accessibilityValue={{ text: String(count) }}>
            <Icon name={mode === 'newConversation' ? 'ChevronLeft' : 'PanelLeft'} size={22} color={theme.tokens.text.primary} />
            {/* A barra não cresce com a fonte: sem teto, o rótulo empurrava a engrenagem para fora da tela. */}
            <Text style={styles.sessionsLabel} numberOfLines={1} maxFontSizeMultiplier={FONT_CAP}>{m.native_sessions()}</Text>
            <View style={styles.badge}><Text style={styles.count} maxFontSizeMultiplier={FONT_CAP}>{count}</Text></View>
          </EdgeButton>
          <View style={styles.spacer} />
          <HealthIcon tour />
          <AssistantButton />
          <CompanyInvitesButton style={styles.icon} />
          {activeId ? <LiveVoiceChatButton serverId={activeId} tourId="home-voice" /> : null}
          <MoreMenu onServers={() => setServersOpen(true)} />
          <Pressable onPress={() => router.push('/config' as never)} style={styles.icon} accessibilityRole="button" accessibilityLabel={m.config_modal_titulo()} hitSlop={4}>
            <Icon name="Settings" size={20} color={theme.tokens.text.secondary} />
          </Pressable>
        </View> : null}
        <CreateSessionSheet keyboardOffset={!tablet && Platform.OS === 'ios' ? insets.top + BAR : undefined}
          home={{ mode: tablet && !demo ? 'newConversation' : mode, focusRequest, onNewConversation: openConversation,
            // No tablet a lista fica na barra ao lado; o centro mostra como instalar.
            sessions: tablet ? demo ? <ScrollView contentContainerStyle={styles.install}>
              <Text accessibilityRole="header" style={styles.installTitle}>{m.install_title()}</Text>
              <InstallSteps />
            </ScrollView> : null : <SessionList onClose={closeDrawer} /> }} />
      </SessionsDrawer>
      <ServerSheet open={serversOpen} onFechar={() => setServersOpen(false)} />
    </Screen>
    </WorkingMarkPaused.Provider>
  );
}

// Custos, Revisões, Servidores, modo noite, as linhas da lista e os tours: com nome no menu do sistema, a engrenagem fica sempre à vista.
// As dicas das linhas e do modo noite e o passo dos tours apontam para este botão.
function MoreMenu({ onServers }: { onServers: () => void }) {
  const router = useRouter();
  const { theme } = useUnistyles();
  const anchor = useTourAnchor('row-layout');
  const more = useTourAnchor('home-more');
  // Só máquina própria tem modo noite: quem entrou só por convite não o vê.
  const ownsMachine = useServers((s) => ownUpdatableServers(s.servers).length > 0);
  const night = useTourAnchor(ownsMachine ? 'home-night' : null);
  const actions = [
    { id: 'costs', title: m.nav_custos(), image: Platform.select({ ios: 'dollarsign.circle' }) },
    { id: 'reviews', title: m.native_review_title(), image: Platform.select({ ios: 'arrow.triangle.pull' }) },
    { id: 'servers', title: m.maquinas_titulo(), image: Platform.select({ ios: 'server.rack' }) },
    ...(ownsMachine ? [{ id: 'night', title: m.night_title(), image: Platform.select({ ios: 'moon' }) }] : []),
    { id: 'row-layout', title: m.native_settings_row_layout_open(), image: Platform.select({ ios: 'list.bullet.rectangle' }) },
    { id: 'tours', title: m.native_tours_button(), image: Platform.select({ ios: 'questionmark.circle' }) },
  ];
  // O id de cada ação é a rota dela; Servidores abre a folha.
  const onPressAction = ({ nativeEvent }: NativeActionEvent) => {
    if (nativeEvent.event === 'tours') reportTourAction('tours');
    if (nativeEvent.event === 'servers') onServers();
    else router.push(`/${nativeEvent.event}` as never);
  };
  // A mesma peça leva três âncoras: as dicas das linhas e do modo noite e o passo dos tours.
  const ref = useCallback((view: View | null) => { anchor.ref(view); more.ref(view); night.ref(view); }, [anchor.ref, more.ref, night.ref]);
  const onLayout = useCallback(() => { anchor.onLayout(); more.onLayout(); night.onLayout(); }, [anchor.onLayout, more.onLayout, night.onLayout]);
  return (
    <View ref={ref} onLayout={onLayout} collapsable={false}>
      <MenuView actions={actions} onPressAction={onPressAction}>
        {/* O Pressable do React Native, sem onPress, como nos outros menus: o leitor de tela abre o menu por ele. */}
        <NativePressable style={styles.icon} accessibilityRole="button" accessibilityLabel={m.mobile_machines_more()}>
          <Icon name="Ellipsis" size={20} color={theme.tokens.text.secondary} />
        </NativePressable>
      </MenuView>
    </View>
  );
}

const BAR = 44;
const FONT_CAP = 1.3;
const styles = StyleSheet.create((theme) => ({
  bar: { flexDirection: 'row', alignItems: 'center', paddingHorizontal: theme.base.space[1] },
  spacer: { flex: 1 },
  install: { width: '100%', maxWidth: 560, alignSelf: 'center', gap: theme.base.space[3], padding: theme.base.space[6] },
  installTitle: { ...theme.type.title, color: theme.tokens.text.primary },
  sessionsShrink: { flexShrink: 1, minWidth: BAR },
  icon: { width: BAR, height: BAR, alignItems: 'center', justifyContent: 'center' },
  sessions: { minHeight: BAR, minWidth: BAR, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[2], flexShrink: 1 },
  sessionsLabel: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary, flexShrink: 1 },
  badge: { minWidth: 22, minHeight: 22, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[1.5], alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.bg.hover },
  count: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary, fontVariant: ['tabular-nums'] },
}));
