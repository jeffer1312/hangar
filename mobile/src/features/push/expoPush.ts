import { useEffect } from 'react';
import { Linking, Platform } from 'react-native';
import { router } from 'expo-router';
import Constants from 'expo-constants';
import * as Notifications from 'expo-notifications';
import { isOwnMachine, subscribeExpoPushForServer, type Server } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { preopenChat } from '../../net/chatOpen';
import { openVaultRequest } from '../vault/target';
import { openWhatsAppDraft } from '../whatsapp/target';
import { getLocale } from '@hangar/core/src/paraglide/runtime';

// Convite (token de convidado), desligado e entrada montada para par externo não recebem push do dono.
const pushable = (s: Server) => isOwnMachine(s) && !s.disabled;

// 'failed' = nenhum servidor aceitou o token (ou nem houve token); 'partial' = só alguns. Nos dois, a volta ao app tenta de novo.
type PushResult = 'registered' | 'partial' | 'denied' | 'unsupported' | 'failed';
let lastResult: PushResult | null = null;
let inflight: Promise<PushResult> | null = null;
let pending: Server[] | null = null;
// A rodada automática que falha não conta: a máquina fora do ar pode já ter o token de antes.
let activationIncomplete = false;
const roundListeners = new Set<() => void>();

export function registerExpoPush(servers: Server[]): Promise<PushResult> {
  return run(servers, true);
}

/** Pedido da pessoa em Notificações: verdadeiro só quando todas as máquinas aceitaram ou o sistema já explica a recusa. */
export async function activateExpoPush(servers: Server[]): Promise<boolean> {
  activationIncomplete = true;
  const result = await run(servers, true);
  activationIncomplete = result === 'failed' || result === 'partial';
  return !activationIncomplete;
}

/** Volta dos ajustes do sistema: quem negou e depois liberou precisa mandar o token agora. */
export async function retryExpoPushIfDenied(servers: Server[]): Promise<PushResult | null> {
  if (lastResult !== 'denied' && lastResult !== 'failed' && lastResult !== 'partial') return null;
  // Quem negou não é perguntado a cada volta; na falha, a pergunta pode nem ter aparecido ainda.
  return run(servers, lastResult === 'failed');
}

// Uma rodada por vez: duas juntas perguntariam duas vezes e buscariam dois tokens. Quem chega no
// meio recebe a rodada em curso, e a lista dele é registrada no fim dela, sem perguntar de novo.
function run(servers: Server[], ask: boolean): Promise<PushResult> {
  if (inflight) { pending = servers; return inflight; }
  inflight = cycle(servers, ask)
    .then((r) => { if (r === 'registered') activationIncomplete = false; return (lastResult = r); }, (e: unknown) => { lastResult = 'failed'; throw e; })
    .finally(() => { inflight = null; pending = null; roundListeners.forEach((notify) => notify()); });
  return inflight;
}

async function cycle(servers: Server[], ask: boolean): Promise<PushResult> {
  let result = await register(servers, ask);
  while (pending && result === 'registered') {
    const next = pending;
    pending = null;
    result = await register(next, false);
  }
  return result;
}

let handlerInstalled = false;
// Sem o handler, o push que chega com o app aberto é descartado; sem som, o Android não mostra o banner.
export function installNotificationHandler(): void {
  if (handlerInstalled) return;
  handlerInstalled = true;
  Notifications.setNotificationHandler({
    handleNotification: async () => ({ shouldShowBanner: true, shouldShowList: true, shouldPlaySound: true, shouldSetBadge: false }),
  });
}

const APNS_TIMEOUT_MS = 15_000;

// Quem sabe se o binário tem o entitlement é a Apple: a OTA é a mesma na App Store e no SideStore, e a
// recusa vem no idioma do aparelho, sempre citando a chave `aps-environment`.
async function iosDeviceToken(): Promise<Notifications.DevicePushToken | null> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  // Sem alcançar a Apple, o iOS não responde nem com erro: sem prazo, a rodada ficaria presa e nada tentaria de novo.
  const timeout = new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error('apns_timeout')), APNS_TIMEOUT_MS); });
  try {
    return await Promise.race([Notifications.getDevicePushTokenAsync(), timeout]);
  } catch (e) {
    if (e instanceof Error && e.message.includes('aps-environment')) return null;
    throw e;
  } finally {
    clearTimeout(timer);
  }
}

/** 'ask' = o sistema ainda não perguntou; 'incomplete' = a pessoa mandou ativar e alguma máquina não registrou; 'unsupported' = iPhone com binário assinado sem push (SideStore). */
export type DevicePushState = 'on' | 'off' | 'ask' | 'incomplete' | 'unsupported';
export async function devicePushState(): Promise<DevicePushState> {
  const { status } = await Notifications.getPermissionsAsync();
  if (lastResult === 'unsupported') return 'unsupported';
  if (status === 'granted') return activationIncomplete ? 'incomplete' : 'on';
  return status === 'denied' ? 'off' : 'ask';
}

/** Avisa no fim de toda rodada, inclusive da que começar depois; devolve o cancelamento. */
export function onPushRoundEnd(notify: () => void): () => void {
  roundListeners.add(notify);
  return () => { roundListeners.delete(notify); };
}

async function register(servers: Server[], ask: boolean): Promise<PushResult> {
  let { status } = await Notifications.getPermissionsAsync();
  // No iOS a recusa é definitiva até a pessoa mudar nos ajustes: nem consulta a Apple.
  if (status !== 'granted' && (!ask || (Platform.OS === 'ios' && status === 'denied'))) return 'denied';
  // Antes de perguntar: quem não pode receber push não vê a pergunta do sistema.
  const devicePushToken = Platform.OS === 'ios' ? await iosDeviceToken() : undefined;
  if (devicePushToken === null) return 'unsupported';
  // O canal precisa existir antes do pedido: no Android 13+ é ele que dispara a pergunta do sistema.
  await Notifications.setNotificationChannelAsync('default', {
    name: 'Hangar',
    importance: Notifications.AndroidImportance.HIGH,
  });
  if (status !== 'granted') ({ status } = await Notifications.requestPermissionsAsync());
  if (status !== 'granted') return 'denied';
  const projectId = Constants.expoConfig?.extra?.eas?.projectId as string | undefined;
  const { data: token } = await Notifications.getExpoPushTokenAsync({ projectId, devicePushToken });
  const locale = getLocale();
  // Servidor fora do ar não impede os outros; a falha de cada um já vai ao diário pelo apiFetch.
  const results = await Promise.allSettled(servers.filter(pushable).map((s) =>
    subscribeExpoPushForServer(s, token, locale)));
  const accepted = results.filter((r) => r.status === 'fulfilled').length;
  if (accepted === 0) return 'failed';
  return accepted === results.length ? 'registered' : 'partial';
}

/** Muda quando o registro precisa ser refeito: servidor entrou ou saiu, foi renomeado, ou o idioma mudou. */
export function pushRegistrationKey(servers: Server[], locale: string): string {
  const parts = servers.filter(pushable).map((s) => `${s.id}\t${s.label}`);
  return parts.length ? [locale, ...parts].join('\n') : '';
}

export function openFromNotification(data: unknown, servers: Server[]): void {
  const d = (data ?? {}) as { server?: unknown; session?: unknown; server_id?: unknown; request_id?: unknown; whatsapp_draft_id?: unknown; assistant_message_id?: unknown; bench_run_id?: unknown; night_report_id?: unknown };
  const known = typeof d.server === 'string' && servers.some((s) => s.id === d.server);
  const ownerKnown = typeof d.server_id === 'string' && servers.some((s) => s.id === d.server_id);
  // Aviso do Assistente: abre a conversa dele, e não as peças, começando pela máquina que avisou.
  if (typeof d.assistant_message_id === 'string' && d.assistant_message_id && ownerKnown) {
    router.push({ pathname: '/assistant', params: { server: d.server_id as string, talk: '1' } } as never);
  // Fim da rodada da bancada: a página dela, na máquina que avisou, mostra o resultado e a rodada ativa.
  } else if (typeof d.bench_run_id === 'string' && d.bench_run_id && ownerKnown) {
    router.push({ pathname: '/config/bench', params: { server: d.server_id as string } } as never);
  // Fim do modo noite: o relatório daquela noite, juntado de todas as máquinas.
  } else if (typeof d.night_report_id === 'string' && d.night_report_id && ownerKnown) {
    router.push({ pathname: '/night-report', params: { id: d.night_report_id } } as never);
  // Rascunho de WhatsApp: a folha mora na raiz do app, como a do cofre.
  } else if (typeof d.whatsapp_draft_id === 'string' && d.whatsapp_draft_id && ownerKnown) {
    openWhatsAppDraft({ serverId: d.server_id as string, draftId: d.whatsapp_draft_id });
    router.push('/');
  // Pedido do cofre: a folha mora na raiz do app; a lista mantém o stream que a carrega.
  } else if (typeof d.request_id === 'string' && d.request_id && ownerKnown) {
    openVaultRequest({ serverId: d.server_id as string, requestId: d.request_id });
    router.push('/');
  } else if (known && typeof d.session === 'string' && d.session) {
    preopenChat(d.server as string, d.session);
    router.push({ pathname: '/s/[server]/[name]', params: { server: d.server as string, name: d.session } });
  } else {
    router.push('/');
  }
}

export function handleNotificationResponse(response: Notifications.NotificationResponse, servers: Server[]): void {
  if (response.actionIdentifier !== Notifications.DEFAULT_ACTION_IDENTIFIER) return;
  openFromNotification(response.notification.request.content.data, servers);
  // Sem limpar, o hook devolve a mesma resposta na próxima montagem e abre de novo.
  Notifications.clearLastNotificationResponse();
}

/** Toque na notificação, inclusive com o app fechado: espera a lista de servidores carregar. */
export function useNotificationNavigation(): void {
  const response = Notifications.useLastNotificationResponse();
  const ready = useServers((s) => s.ready);
  useEffect(() => {
    if (ready && response) handleNotificationResponse(response, useServers.getState().servers);
  }, [ready, response]);
}

export function openNotificationSettings(): Promise<void> {
  return Linking.openSettings();
}
