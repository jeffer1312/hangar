import { baseOf, configureApi, configureLocale, decidirRota, definirArmazem, estaDesligado, isServerParked, respondeuRecentemente, retryAfterMs, rotaDecidida } from '@hangar/core';
import Constants from 'expo-constants';
import { Dimensions } from 'react-native';
import { useServers } from '../stores/servers';
import { prefs } from '../stores/prefs';
import { configureChatTails, preopenChat } from '../stores/chat';
import * as chatTails from '../stores/chatTails';
import { setChatPreopener } from './chatOpen';
import { configureBootSnapshotStorage, connectAccountChanged, setConnectAccount, setHideChildrenChoice, setMachineOnline, setPairNotice } from '../stores/sessions';
import { useConnect } from '../features/connect/connectStore';
import { receiveHideChildren } from '../features/sessions/hideChildren';
import { useAparencia } from '../stores/aparencia';
import { useRowOptions } from '../stores/rowOptions';
import { useTabletPrefs } from '../stores/tabletPrefs';
import { rowLayoutNow } from '../stores/rowLayout';
import { useHandsFree } from '../stores/handsFree';
import { useDeliveryMode } from '../chat/useQueueDelivery';
import { CONVERSA_PADRAO } from '../theme/aplicarMaterial';
import { TABLET_MIN_SIDE } from '../features/tablet/layout';
import { resolveLocale } from './bootstrapLocale';
import { settingsValues } from './settingsSnapshot';
import { updateDeviceId } from '../features/updates/pending';
import { createEventSource } from './sse';
import { installHttpFetch } from './httpFetch';
import { installDemoFetch, isDemoUrl, openDemoEventSource } from './demo';
import { iniciarDiag } from './diag';
import { deviceIdentity, deviceReady, loadDeviceId } from './deviceIdentity';
import { secureRandom } from './secureRandom';
import { toast } from '../ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';

export function configureCore() {
  definirArmazem({
    getItem: (key) => prefs.getString(key) ?? null,
    setItem: (key, value) => prefs.set(key, value),
    removeItem: (key) => { prefs.remove(key); },
  });
  configureBootSnapshotStorage(prefs);
  configureChatTails(chatTails);
  setChatPreopener(preopenChat);
  // O cofre pode já ter sido lido antes daqui.
  chatTails.keepTailsOf(useServers.getState());
  useServers.subscribe(chatTails.keepTailsOf);
  // O app usa o runtime do paraglide do core: configureLocale vale para as mensagens dos dois.
  // Escolha manual em Configurações vence o idioma do aparelho; `system` volta a segui-lo.
  const locale = () => resolveLocale(useAparencia.getState().idioma);
  configureApi({
    getBaseUrl: () => {
      const a = useServers.getState().active();
      return a ? baseOf(a) : '';
    },
    rememberLan: (id, lan, source) => useServers.getState().rememberLan(id, lan, source),
    getToken: () => useServers.getState().active()?.token ?? null,
    onSessionWarnings: (warnings) => toast.aviso(warnings.join('\n')),
    onUnauthorized: () => {
      const a = useServers.getState().active();
      if (a) useServers.getState().markInvalid(a.id);
    },
    // Convite de par recusado (401/410) é par encerrado: a entrada fica marcada, nunca é removida.
    onInviteEnded: (id) => {
      const alvo = id ?? useServers.getState().active()?.id;
      if (alvo) useServers.getState().markEnded(alvo);
    },
    origin: null,
    createEventSource: (url, opts) => (isDemoUrl(url) ? openDemoEventSource(url) : createEventSource(url, opts)),
    deviceIdentity,
    deviceName: () => Constants.deviceName ?? null,
    deviceReady,
    secureRandom,
  });
  void loadDeviceId();
  setPairNotice((text) => toast.aviso(text));
  setHideChildrenChoice((server, choice) => receiveHideChildren(server, choice, (err) => {
    toast.aviso(`${m.mobile_beta_hide_children()}: ${err instanceof Error ? err.message : String(err)}`);
  }));
  // A conta guardada vale para a lista mesmo sem a tela do Connect ter aberto.
  setConnectAccount(async () => {
    await useConnect.getState().load();
    return useConnect.getState().account;
  });
  setMachineOnline(() => { void useConnect.getState().syncAccount(); });
  // Sair ou trocar de conta fecha na hora o stream de avisos da anterior, com o token dela.
  useConnect.subscribe((state, previous) => {
    if (state.account?.token !== previous.account?.token || state.account?.serviceUrl !== previous.account?.serviceUrl) connectAccountChanged();
    // As máquinas continuam na lista depois da saída: as conversas guardadas não sairiam com elas.
    if (previous.account && previous.account.name !== state.account?.name) {
      try { chatTails.clearTails(); } catch { /* já está no diário, e a saída não volta atrás por isto */ }
    }
  });
  configureLocale({ getLocale: locale });
  installHttpFetch();
  installDemoFetch();
  iniciarDiag(() => {
    const a = useAparencia.getState();
    const { width, height } = Dimensions.get('window');
    const tablet = Math.min(width, height) >= TABLET_MIN_SIDE;
    return {
      values: settingsValues({
        theme: a.tema, background: a.fundo, backgroundEffect: a.efeito, palette: a.paleta, reading: a.leitura,
        textScale: a.conversa.texto, defaultTextScale: CONVERSA_PADRAO.texto, toolLook: a.ferramentas,
        thinkingTools: a.pensamentoTools, taskList: a.tarefas, tableChart: a.graficoTabela,
        askHighlight: a.destaquePergunta, answerButtons: a.answerButtons, listGroup: a.agrupar, sessionOrder: a.sessionOrder,
        homeScreen: a.homeScreen, language: a.idioma,
        tabletBar: tablet ? useTabletPrefs.getState().placement : undefined,
        delivery: useDeliveryMode.getState().mode, handsFree: useHandsFree.getState().on,
        rows: { layout: rowLayoutNow(), tabsFull: useTabletPrefs.getState().tabsDetail === 'full', tablet },
        rowOptions: useRowOptions.getState().options,
      }),
      device: updateDeviceId(),
    };
  });
  prewarmServerRoutes();
}

/**
 * Antecipa a decisão de rota dos servidores habilitados logo após o cofre carregar,
 * em paralelo à montagem inicial da árvore React (chamadas simultâneas dividem a mesma promessa).
 */
export function prewarmServerRoutes(): void {
  const state = useServers.getState();
  const ready = state.ready ? Promise.resolve() : state.load();
  void ready.then(() => {
    const { servers, activeId } = useServers.getState();
    const active = servers.find((s) => s.id === activeId);
    const ordered = active ? [active, ...servers.filter((s) => s.id !== active.id)] : servers;
    for (const server of ordered) {
      if (server.disabled || server.inviteEnded || isServerParked(server.id) || estaDesligado(server.id) || rotaDecidida(server.id)) {
        continue;
      }
      if (server.id !== activeId && retryAfterMs(server.id) > 0 && !respondeuRecentemente(server.id)) {
        continue;
      }
      void decidirRota(server);
    }
  }).catch(() => {});
}
