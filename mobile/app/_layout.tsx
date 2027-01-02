import 'react-native-url-polyfill/auto';
import '../src/theme/unistyles';
import { Component, Suspense, lazy, useEffect, useMemo, useRef, useState, type ComponentProps, type ReactNode } from 'react';
import { AppState, Dimensions, Platform, View, type AppStateStatus } from 'react-native';
import { DarkTheme, DefaultTheme, Stack, ThemeProvider, router, useGlobalSearchParams, usePathname, useRouter, useSegments } from 'expo-router';
import { useUnistyles } from 'react-native-unistyles';
import { GestureHandlerRootView } from 'react-native-gesture-handler';
// Sem o KeyboardProvider, KeyboardStickyView/KeyboardChatScrollView lançam em runtime
import { KeyboardProvider } from 'react-native-keyboard-controller';
import { configureCore } from '../src/net/configureCore';
import { useServers } from '../src/stores/servers';
import { discoverSavedMachines } from '../src/features/machines/importMachines';
import { setChatsForeground, syncChatTranscripts } from '../src/stores/chat';
import { setQueueDeliveryForeground } from '../src/chat/useQueueDelivery';
import { setMachineDiscovery, useSessions } from '../src/stores/sessions';
import { aplicarTemaSalvo, setTabletTextScale, useAparencia } from '../src/stores/aparencia';
import { isTabletLandscape, useTabletLandscape } from '../src/features/tablet/layout';
import { TabletShell } from '../src/features/tablet/TabletShell';
import { aplicarMaterial } from '../src/theme/aplicarMaterial';
import { Toaster, toast } from '../src/ui/Toast';
import { RootLayerHost, useRootLayerOpen } from '../src/ui/RootLayer';
import { applyOrientationLock, reportLockFailure } from '../src/features/tablet/orientationLock';
import { onFatalErrorStored, setFatalErrorRoute, takeFatalErrorNotice } from '../src/net/fatalErrors';
import * as m from '@hangar/core/src/paraglide/messages';
import { installNotificationHandler, pushRegistrationKey, registerExpoPush, retryExpoPushIfDenied, useNotificationNavigation } from '../src/features/push/expoPush';
import { reportPushError } from '../src/features/push/reportPushError';
import { getLocale } from '@hangar/core/src/paraglide/runtime';
import { autoReportUnanswered, ownUpdatableServers, registrarDiag, telemetryUnanswered } from '@hangar/core';
import { OverlayPanel } from '../src/ui/OverlayPanel';
import { askAutoReport, askTelemetry } from '../src/features/machines/startupQuestions';
import { askMainMachine, retryMainMachine, useMainMachine } from '../src/features/mainMachine/store';
import { dropLegacyPendingNews, loadArrivedNews, whatsNewHref } from '../src/features/updates/pending';
import { configureVideoCache } from '../src/features/attachments/videoCache';
import { trackStateSince } from '../src/features/sessions/rowParts';
import { useNightWatch } from '../src/features/night/useNightWatch';
import { AiConsentHost } from '../src/features/aiConsent/AiConsentSheet';
import { createForegroundReturnTracker } from '../src/net/foregroundTracker';
import { holdDiagUploads } from '../src/net/diagHold';
import { trimMemoryOnBackground } from '../src/net/memoryTrim';
import { updateOnReturn } from '../src/net/liveUpdate';
import { restartHeld } from '../src/net/restartHold';
import { useVoiceAudioState } from '../src/features/voice/audioSession';
import { scheduleAfterFirstSessions } from '../src/net/startupDeferral';
import { WorkingMarkPaused } from '../src/ui/WorkingMark';
import { VoiceOrbRootSlot } from '../src/features/voice/VoiceOrbSlot';
import { screenRemoved } from '../src/net/uiRuntime';

const DeferredOverlays = lazy(() => import('../src/features/layout/DeferredOverlays'));

class OverlayBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  componentDidCatch(error: unknown) {
    registrarDiag({ evento: 'layout.overlays_failed', nivel: 'erro', codigo: 'deferred_overlays_failed', detalhe: error instanceof Error ? error.message : String(error) });
  }
  render() { return this.state.failed ? null : this.props.children; }
}

configureCore();
// No carregamento do módulo, antes de qualquer tela: o expo-video recusa mudar o teto com algum player vivo.
configureVideoCache().catch((e: unknown) => {
  registrarDiag({ evento: 'video.cache_limit_failed', nivel: 'erro', codigo: 'video_cache_limit_failed', detalhe: e instanceof Error ? e.message : String(e) });
});
aplicarTemaSalvo();
aplicarMaterial(useAparencia.getState(), {
  escalaTexto: isTabletLandscape(Dimensions.get('window')) ? 19 / 17 : 1,
});
installNotificationHandler();

function TabletTextScaleSync() {
  const tablet = useTabletLandscape();
  useEffect(() => { setTabletTextScale(tablet); }, [tablet]);
  return null;
}

/** Toda rota em `transparentModal` é uma folha do Android. */
const sheetLayout: ComponentProps<typeof Stack>['screenLayout'] = ({ options, navigation, children }) => (
  options.presentation === 'transparentModal' ? <OverlayPanel onClose={() => { if (navigation.canGoBack()) navigation.goBack(); else router.replace('/'); }}>{children}</OverlayPanel> : <>{children}</>
);

export default function Layout() {
  const router = useRouter();
  const segments = useSegments();
  // Instalar e Ajuda abrem também no meio do cadastro, antes de existir máquina.
  const withoutServer = segments[0] === 'login' || segments[0] === 'connect' || segments[0] === 'connect-login' || segments[0] === 'convite' || segments[0] === 'importar'
    || segments[0] === 'install' || segments[0] === 'help';
  const pathname = usePathname();
  const params = useGlobalSearchParams<{ server?: string | string[]; name?: string | string[] }>();
  const tablet = useTabletLandscape();
  const { theme, rt } = useUnistyles();
  const dark = rt.themeName === 'dark';
  const windowColor = theme.tokens.bg.base;
  // Sem tema próprio a navegação pinta o cinza claro padrão atrás das telas, e ele aparece nas
  // transições. Objeto estável: o Layout redesenha a cada navegação.
  const windowTheme = useMemo(() => {
    const base = dark ? DarkTheme : DefaultTheme;
    return { ...base, colors: { ...base.colors, background: tablet ? 'transparent' : windowColor, card: windowColor } };
  }, [dark, tablet, windowColor]);
  // No Android a folha é o `OverlayPanel` (`sheetLayout`), sobre uma tela transparente.
  const sheetOptions = Platform.OS === 'android'
    ? { presentation: 'transparentModal' as const, animation: 'slide_from_bottom' as const, headerShown: false }
    : {
      presentation: 'formSheet' as const, headerShown: false, sheetAllowedDetents: [0.92], sheetGrabberVisible: true,
      contentStyle: { backgroundColor: windowColor },
    };
  const serverId = Array.isArray(params.server) ? params.server[0] : params.server;
  const name = Array.isArray(params.name) ? params.name[0] : params.name;
  const selected = pathname.startsWith('/s/') && serverId && name ? { serverId, name } : undefined;
  setFatalErrorRoute(segments);
  const onList = useRef(false);
  onList.current = pathname === '/';
  const ready = useServers((s) => s.ready);
  const vaultReadable = useServers((s) => s.vaultReadable);
  const loginWhileUnread = useRef(false);
  const servers = useServers((s) => s.servers);
  const aviso = useServers((s) => s.aviso);
  const limparAviso = useServers((s) => s.limparAviso);
  const [overlaysReady, setOverlaysReady] = useState(false);
  const [appForeground, setAppForeground] = useState(() => (AppState.currentState ?? 'active') !== 'background');
  const [startupDeferredReady, setStartupDeferredReady] = useState(false);

  useEffect(() => {
    let cancelled = false;
    let firstFrame: number | undefined;
    let secondFrame: number | undefined;
    let fallbackTimer: ReturnType<typeof setTimeout> | undefined;
    // Duplo requestAnimationFrame garante que o Frame 0 foi submetido antes de avaliar/montar os overlays globais.
    if (typeof requestAnimationFrame === 'function') {
      firstFrame = requestAnimationFrame(() => {
        secondFrame = requestAnimationFrame(() => { if (!cancelled) setOverlaysReady(true); });
      });
    } else {
      fallbackTimer = setTimeout(() => { if (!cancelled) setOverlaysReady(true); }, 0);
    }
    return () => {
      cancelled = true;
      if (firstFrame !== undefined) cancelAnimationFrame(firstFrame);
      if (secondFrame !== undefined) cancelAnimationFrame(secondFrame);
      if (fallbackTimer !== undefined) clearTimeout(fallbackTimer);
    };
  }, []);

  useEffect(() => {
    const apply = (screen = Dimensions.get('screen')) => {
      applyOrientationLock(screen).catch(reportLockFailure);
    };
    apply();
    const subscription = Dimensions.addEventListener('change', ({ screen }) => apply(screen));
    return () => subscription.remove();
  }, []);

  useEffect(() => {
    const notice = () => {
      try { if (takeFatalErrorNotice()) toast.aviso(m.native_last_error_available()); }
      catch { toast.erro(m.native_last_error_read_failed()); }
    };
    notice();
    // A queda nativa da vida anterior pode chegar do iOS depois desta abertura.
    return onFatalErrorStored(notice);
  }, []);

  useEffect(() => {
    setMachineDiscovery((server) => { void discoverSavedMachines([server]); });
    // `mobile/index.js` já dispara o carregamento do cofre; aqui só garante caso a tela monte direto.
    if (!useServers.getState().ready) void useServers.getState().load();
    return () => setMachineDiscovery(() => {});
  }, []);

  // Único dono do primeiro plano: os stores conservam transcript, pergunta e rascunho ao sair
  // e ignoram repetição do mesmo estado, então voltar não duplica REST/SSE.
  useEffect(() => {
    // Só listas já carregadas ao vivo alimentam `syncChatTranscripts`: snapshot de boot pode trazer
    // `jsonl`/`lifecycle_id` antigos e causaria reset/rebind indevido ao chegar a lista atual.
    const liveRowsOf = (state: ReturnType<typeof useSessions.getState>) =>
      state.byServer ? state.byServer.filter((bucket) => bucket.loaded).flatMap((bucket) => bucket.sessions) : state.rows;
    const initialState = useSessions.getState();
    syncChatTranscripts(liveRowsOf(initialState));
    trackStateSince(initialState.rows);
    // Antes do desenho da lista nova: os tempos das linhas leem o início que esta gravação deixou.
    return useSessions.subscribe((state) => {
      syncChatTranscripts(liveRowsOf(state));
      trackStateSince(state.rows);
    });
  }, []);

  useEffect(() => {
    const initial = AppState.currentState ?? 'active';
    const tracker = createForegroundReturnTracker(initial);
    const active = tracker.isForeground();
    let leftAt = Date.now();
    setAppForeground(active);
    setChatsForeground(active);
    setQueueDeliveryForeground(active);
    useSessions.getState().setForeground(active);
    const subscription = AppState.addEventListener('change', (state: AppStateStatus) => {
      const { enteredBackground, returnedFromBackground } = tracker.onChange(state);
      if (enteredBackground) {
        leftAt = Date.now();
        setAppForeground(false);
        setChatsForeground(false);
        setQueueDeliveryForeground(false);
        useSessions.getState().setForeground(false);
        // O iPhone avisa quando falta memória e limpa ali; no Android o aviso pode não vir.
        if (Platform.OS === 'android') void trimMemoryOnBackground();
      } else if (returnedFromBackground) {
        holdDiagUploads();
        setAppForeground(true);
        setChatsForeground(true);
        setQueueDeliveryForeground(true);
        useSessions.getState().setForeground(true);
        void updateOnReturn(Date.now() - leftAt, () => {
          const audio = useVoiceAudioState.getState();
          return onList.current && !restartHeld() && !audio.voiceActive && audio.dictations === 0;
        });
        retryExpoPushIfDenied(useServers.getState().servers).catch(reportPushError);
      }
    });
    return () => subscription.remove();
  }, []);

  // Adia novidades, perguntas iniciais e push até a primeira lista viva chegar (ou prazo curto)
  // para não disputar rede nem CPU com o primeiro `/api/sessions`.
  useEffect(() => {
    if (!ready || withoutServer || startupDeferredReady) return;
    return scheduleAfterFirstSessions({
      getState: () => useSessions.getState(),
      subscribe: (listener) => useSessions.subscribe(listener),
      getActiveId: () => useServers.getState().activeId,
      onReady: () => setStartupDeferredReady(true),
    });
  }, [ready, withoutServer, startupDeferredReady]);

  // A máquina principal vem antes das novidades e das perguntas. Máquina que entra depois recebe a escolha, ou abre a pergunta.
  const ownMachines = ownUpdatableServers(servers).map((s) => s.id).join('|');
  const choosingMain = useMainMachine((s) => s.asking || s.deciding !== null);
  const viewing = useRootLayerOpen();
  const covered = viewing || choosingMain;
  const mainChecked = useMainMachine((s) => s.checked);
  const mainMachine = useRef<Promise<void>>(Promise.resolve());
  useEffect(() => {
    if (!ready || withoutServer || !startupDeferredReady) return;
    mainMachine.current = askMainMachine();
  }, [ready, withoutServer, startupDeferredReady, ownMachines]);

  // O que chegou ao servidor ativo, inclusive pela atualização automática: após a primeira lista e no retorno real do fundo.
  useEffect(() => {
    if (!ready || withoutServer || !startupDeferredReady) return;
    dropLegacyPendingNews();
    let alive = true;
    const check = () => {
      const { servers: list, activeId } = useServers.getState();
      const server = list.find((s) => s.id === activeId);
      if (server) void loadArrivedNews(server).then((show) => { if (show && alive) router.push(whatsNewHref(server.id)); });
    };
    const checkAfterMain = () => { void mainMachine.current.then(() => { if (alive) check(); }); };
    checkAfterMain();
    const tracker = createForegroundReturnTracker(AppState.currentState ?? 'active');
    const subscription = AppState.addEventListener('change', (state) => {
      if (!tracker.onChange(state).returnedFromBackground) return;
      mainMachine.current = retryMainMachine();
      checkAfterMain();
    });
    return () => { alive = false; subscription.remove(); };
  }, [ready, withoutServer, startupDeferredReady]);

  // Modo noite: faixa, prazo das perguntas e o relatório da volta.
  useNightWatch(ready && !withoutServer && startupDeferredReady);

  // Relatório automático da atualização e telemetria: uma pergunta de cada, após a primeira lista, para as
  // máquinas próprias sem resposta. Uma depois da outra, para não empilhar dois avisos. A cadeia
  // não é cortada quando ready/withoutServer mudam: o ref já impede repetir, e cortar perderia a telemetria.
  const autoReportAsked = useRef(false);
  useEffect(() => {
    if (!ready || withoutServer || !startupDeferredReady || autoReportAsked.current) return;
    autoReportAsked.current = true;
    void (async () => {
      await mainMachine.current;
      const currentServers = useServers.getState().servers;
      const telemetryPending = telemetryUnanswered(currentServers);
      const report = await autoReportUnanswered(currentServers);
      if (report.length) await askAutoReport(report);
      const telemetry = await telemetryPending;
      if (telemetry.length) await askTelemetry(telemetry);
    })().catch((e) => {
      registrarDiag({ evento: 'startup.questions_failed', nivel: 'erro', codigo: 'startup_questions_failed', detalhe: e instanceof Error ? e.message : String(e) });
    });
  }, [ready, withoutServer, startupDeferredReady]);

  useNotificationNavigation();
  // A lista se regrava por outros motivos (rede local aprendida); só servidor, nome ou idioma refazem o registro.
  useAparencia((s) => s.idioma); // re-renderiza para o getLocale abaixo ler o idioma novo
  const pushKey = pushRegistrationKey(servers, getLocale());
  useEffect(() => {
    if (!ready || !pushKey || (!startupDeferredReady && !withoutServer)) return;
    registerExpoPush(useServers.getState().servers).catch(reportPushError);
  }, [ready, pushKey, startupDeferredReady, withoutServer]);

  useEffect(() => {
    if (!ready) return;
    if (servers.length === 0 && !withoutServer) {
      loginWhileUnread.current = !vaultReadable;
      router.replace('/login');
    } else if (loginWhileUnread.current && servers.length > 0 && vaultReadable) {
      // O cofre que não abria foi lido de novo sozinho: quem caiu no login por isso volta para as máquinas dele.
      loginWhileUnread.current = false;
      if (segments[0] === 'login') router.replace('/');
    }
  }, [ready, servers.length, withoutServer, vaultReadable]);

  // Aqui, e não na lista de sessões: as duas formas de perder um servidor (keystore que recusou a
  // escrita, token que o servidor rejeitou) acontecem com qualquer tela aberta, inclusive dentro
  // de um chat. O layout é o único lugar montado o tempo todo.
  useEffect(() => {
    if (!aviso) return;
    if (aviso.tipo === 'identification') toast.aviso(aviso.message);
    else toast.erro(
      aviso.tipo === 'token'
        ? m.servidores_aviso_token({ label: aviso.label })
        : aviso.tipo === 'server_unread'
          ? m.servers_warning_server_unread({ label: aviso.label, field: aviso.field })
          : aviso.tipo === 'vault_unread'
            ? m.servers_warning_vault_unread()
            : m.servidores_aviso_persistencia(),
    );
    limparAviso();
  }, [aviso, limparAviso]);

  return (
    <WorkingMarkPaused.Provider value={!appForeground}>
    <KeyboardProvider>
      <TabletTextScaleSync />
      {/* Entre uma tela sair e a outra ser desenhada aparece o que está atrás: sem cor, era o cinza do sistema. */}
      <GestureHandlerRootView style={{ flex: 1, backgroundColor: windowColor }}>
        {/* Com a pergunta ou o visor por cima, o leitor de tela não entra no que ela cobre. `collapsable`: sem view própria sempre, as telas trocariam de pai ao abrir a pergunta. */}
        <View collapsable={false} style={{ flex: 1 }} accessibilityElementsHidden={covered} importantForAccessibility={covered ? 'no-hide-descendants' : 'auto'}>
        <TabletShell active={tablet && !withoutServer} selected={selected}>
        <ThemeProvider value={windowTheme}>
        <Stack screenOptions={{ headerShown: false }} screenLayout={sheetLayout} screenListeners={{ beforeRemove: screenRemoved }}>
          {/* Android: página inteira, com o teclado e a folha de Opções do formulário sobre ela. */}
          <Stack.Screen
            name="create"
            options={Platform.OS === 'android'
              ? { presentation: 'card', headerShown: false }
              : sheetOptions}
          />
          {/* Página inteira, como no desktop: são várias páginas com ida e volta, e na folha arrastar fechava tudo. */}
          <Stack.Screen name="config" options={{ headerShown: false }} />
          <Stack.Screen name="costs" options={{ presentation: 'card', headerShown: false }} />
          <Stack.Screen name="stats" options={{ presentation: 'card', headerShown: false }} />
          <Stack.Screen name="s/[server]/[name]/index" options={tablet ? { animation: 'none' } : {}} />
          {/* Página inteira, como a do T3: voltar pelo cabeçalho e pelo gesto. */}
          <Stack.Screen name="s/[server]/[name]/page" options={{ headerShown: false }} />
          <Stack.Screen name="s/[server]/[name]/ask" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/activity" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/orchestration" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/loop" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/pair" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/files" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/git" options={Platform.OS === 'android'
            ? { presentation: 'card', headerShown: true }
            : sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/account" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/machine-move" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/terminal" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/attachments" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/codex-limits" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/bastao" options={sheetOptions} />
          <Stack.Screen name="s/[server]/[name]/work-review" options={sheetOptions} />
          <Stack.Screen name="share-to" dangerouslySingular />
          <Stack.Screen name="update-confirm" options={sheetOptions} />
          <Stack.Screen name="whats-new" options={sheetOptions} />
          <Stack.Screen name="row-layout" options={sheetOptions} />
          <Stack.Screen name="tours" options={sheetOptions} />
          <Stack.Screen name="night" options={sheetOptions} />
        </Stack>
        </ThemeProvider>
        </TabletShell>
        </View>
        <View collapsable={false} pointerEvents="box-none" accessibilityElementsHidden={viewing}
          importantForAccessibility={viewing ? 'no-hide-descendants' : 'auto'}>
          <VoiceOrbRootSlot />
        </View>
        {/* Depois da orbe da voz: ela cobriria os controles do vídeo. */}
        <RootLayerHost />
        {/* Fora dos overlays adiados: o primeiro envio pode sair antes deles montarem, e sem a folha ele é recusado. */}
        <OverlayBoundary>
          <AiConsentHost />
        </OverlayBoundary>
        {overlaysReady ? (
          <OverlayBoundary>
            <Suspense fallback={null}>
              <DeferredOverlays tourEnabled={!withoutServer && mainChecked && !choosingMain} />
            </Suspense>
          </OverlayBoundary>
        ) : null}
        <Toaster position="top-center" />
      </GestureHandlerRootView>
    </KeyboardProvider>
    </WorkingMarkPaused.Provider>
  );
}
