import { beforeEach, describe, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({
  os: 'android',
  permission: 'granted',
  subscribe: vi.fn(),
  push: vi.fn(),
  getToken: vi.fn(async () => ({ data: 'ExponentPushToken[abc]' })),
  deviceToken: vi.fn(async () => ({ type: 'ios', data: 'apns-1' })),
  request: vi.fn(),
  channel: vi.fn(async () => null),
  handler: vi.fn(),
  clear: vi.fn(),
}));

vi.mock('react-native', () => ({ Platform: { get OS() { return h.os; } }, Linking: { openSettings: vi.fn() } }));
vi.mock('expo-router', () => ({ router: { push: h.push } }));
vi.mock('expo-constants', () => ({ default: { expoConfig: { extra: { eas: { projectId: 'proj-1' } } } } }));
vi.mock('expo-notifications', () => ({
  AndroidImportance: { HIGH: 4 },
  setNotificationChannelAsync: h.channel,
  getPermissionsAsync: vi.fn(async () => ({ status: h.permission })),
  requestPermissionsAsync: h.request.mockImplementation(async () => ({ status: h.permission })),
  getExpoPushTokenAsync: h.getToken,
  getDevicePushTokenAsync: h.deviceToken,
  setNotificationHandler: h.handler,
  clearLastNotificationResponse: h.clear,
  DEFAULT_ACTION_IDENTIFIER: 'default-action',
}));
vi.mock('@hangar/core', () => ({
  subscribeExpoPushForServer: h.subscribe,
  isOwnMachine: (s: { invite?: unknown; ephemeral?: unknown; removed?: unknown }) => !s.invite && !s.ephemeral && !s.removed,
}));
vi.mock('@hangar/core/src/paraglide/runtime', async (importOriginal) => ({ ...await importOriginal<object>(), getLocale: () => 'pt' }));
vi.mock('../../stores/servers', () => ({ useServers: vi.fn() }));

import { activateExpoPush, devicePushState, handleNotificationResponse, installNotificationHandler, onPushRoundEnd, openFromNotification, pushRegistrationKey, registerExpoPush, retryExpoPushIfDenied } from './expoPush';
import { openWhatsAppDraft, useWhatsAppTarget } from '../whatsapp/target';
import { setChatPreopener } from '../../net/chatOpen';

const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 't1' };
const work = { id: 'work', label: 'Trabalho', baseUrl: 'https://work.test', token: 't2' };

beforeEach(() => {
  h.os = 'android';
  h.permission = 'granted';
  h.subscribe.mockReset();
  h.push.mockReset();
  h.getToken.mockClear();
  h.deviceToken.mockClear();
  h.request.mockClear();
  h.channel.mockClear();
  h.clear.mockClear();
});

describe('registerExpoPush', () => {
  it('iOS com o entitlement registra com o token da Apple', async () => {
    h.os = 'ios';
    expect(await registerExpoPush([casa])).toBe('registered');
    expect(h.getToken).toHaveBeenCalledWith({ projectId: 'proj-1', devicePushToken: { type: 'ios', data: 'apns-1' } });
    expect(h.subscribe).toHaveBeenCalledWith(casa, 'ExponentPushToken[abc]', 'pt');
  });

  it('iOS com falha passageira da Apple reporta o erro e tenta de novo na volta', async () => {
    h.os = 'ios';
    h.permission = 'undetermined';
    h.deviceToken.mockRejectedValueOnce(new Error('sem conexão com o serviço de push'));
    await expect(registerExpoPush([casa])).rejects.toThrow('sem conexão');
    expect(h.request).not.toHaveBeenCalled();
    h.request.mockImplementationOnce(async () => ({ status: 'granted' }));
    expect(await retryExpoPushIfDenied([casa])).toBe('registered');
    expect(h.request).toHaveBeenCalledTimes(1);
  });

  it('iOS sem alcançar a Apple desiste no prazo e tenta de novo na volta', async () => {
    h.os = 'ios';
    h.permission = 'undetermined';
    vi.useFakeTimers();
    try {
      h.deviceToken.mockImplementationOnce(() => new Promise(() => {}));
      const stuck = expect(registerExpoPush([casa])).rejects.toThrow('apns_timeout');
      await vi.runAllTimersAsync();
      await stuck;
    } finally {
      vi.useRealTimers();
    }
    expect(h.request).not.toHaveBeenCalled();
    h.request.mockImplementationOnce(async () => ({ status: 'granted' }));
    expect(await retryExpoPushIfDenied([casa])).toBe('registered');
    expect(h.request).toHaveBeenCalledTimes(1);
  });

  it('estado do aparelho separa ligado, negado e ainda não perguntado', async () => {
    h.os = 'ios';
    await registerExpoPush([casa]);
    expect(await devicePushState()).toBe('on');
    h.subscribe.mockRejectedValueOnce(new Error('500'));
    await registerExpoPush([casa]);
    expect(await devicePushState()).toBe('on');
    h.permission = 'denied';
    expect(await devicePushState()).toBe('off');
    h.permission = 'undetermined';
    expect(await devicePushState()).toBe('ask');
  });

  it('ativar pela tela mostra a falta de uma máquina até o registro completo', async () => {
    const ended = vi.fn();
    const stop = onPushRoundEnd(ended);
    h.subscribe.mockRejectedValueOnce(new Error('500'));
    expect(await activateExpoPush([casa, work])).toBe(false);
    expect(await devicePushState()).toBe('incomplete');
    h.getToken.mockRejectedValueOnce(new Error('sem token'));
    await expect(activateExpoPush([casa])).rejects.toThrow('sem token');
    expect(await devicePushState()).toBe('incomplete');
    expect(await retryExpoPushIfDenied([casa, work])).toBe('registered');
    expect(await devicePushState()).toBe('on');
    expect(ended).toHaveBeenCalledTimes(3);
    stop();
    await registerExpoPush([casa]);
    expect(ended).toHaveBeenCalledTimes(3);
  });

  it('iOS sem o entitlement (SideStore) não pede permissão nem insiste na volta', async () => {
    h.os = 'ios';
    const refused = new Error('nenhuma string de direito “aps-environment” válida encontrada para o aplicativo');
    h.deviceToken.mockRejectedValueOnce(refused);
    h.permission = 'undetermined';
    expect(await registerExpoPush([casa])).toBe('unsupported');
    expect(h.request).not.toHaveBeenCalled();
    expect(h.getToken).not.toHaveBeenCalled();
    expect(await retryExpoPushIfDenied([casa])).toBeNull();
    expect(await devicePushState()).toBe('unsupported');
    h.permission = 'granted';
    expect(await devicePushState()).toBe('unsupported');
  });

  it('iOS com a permissão negada não consulta a Apple', async () => {
    h.os = 'ios';
    h.permission = 'denied';
    expect(await registerExpoPush([casa])).toBe('denied');
    expect(h.deviceToken).not.toHaveBeenCalled();
  });

  it('permissão negada não busca token', async () => {
    h.permission = 'denied';
    expect(await registerExpoPush([casa])).toBe('denied');
    expect(h.getToken).not.toHaveBeenCalled();
    expect(h.subscribe).not.toHaveBeenCalled();
  });

  it('um POST por servidor com o mesmo token e o id de cada um', async () => {
    expect(await registerExpoPush([casa, work])).toBe('registered');
    expect(h.getToken).toHaveBeenCalledWith({ projectId: 'proj-1' });
    expect(h.subscribe).toHaveBeenCalledTimes(2);
    expect(h.subscribe).toHaveBeenCalledWith(casa, 'ExponentPushToken[abc]', 'pt');
    expect(h.subscribe).toHaveBeenCalledWith(work, 'ExponentPushToken[abc]', 'pt');
  });

  it('falha num servidor não impede o outro, e a volta ao app tenta de novo', async () => {
    h.subscribe.mockImplementation(async (s: { id: string }) => { if (s.id === 'casa') throw new Error('404'); });
    expect(await registerExpoPush([casa, work])).toBe('partial');
    expect(await devicePushState()).toBe('on');
    expect(h.subscribe).toHaveBeenCalledWith(work, 'ExponentPushToken[abc]', 'pt');
    h.subscribe.mockReset();
    expect(await retryExpoPushIfDenied([casa, work])).toBe('registered');
  });

  it('nenhum servidor aceitou (ou lista vazia) é falha, não registro', async () => {
    h.subscribe.mockRejectedValue(new Error('500'));
    expect(await registerExpoPush([casa, work])).toBe('failed');
    expect(await registerExpoPush([])).toBe('failed');
  });

  it('chamada no meio da pergunta não pergunta de novo e registra a lista nova no fim', async () => {
    h.permission = 'undetermined';
    let answer!: () => void;
    h.request.mockImplementationOnce(() => new Promise((r) => { answer = () => r({ status: 'granted' }); }));
    const first = registerExpoPush([casa]);
    const second = registerExpoPush([casa, work]);
    expect(second).toBe(first);
    await vi.waitFor(() => expect(answer).toBeDefined());
    h.permission = 'granted';
    answer();
    expect(await first).toBe('registered');
    expect(h.request).toHaveBeenCalledTimes(1);
    expect(h.subscribe).toHaveBeenCalledWith(work, 'ExponentPushToken[abc]', 'pt');
  });

  it('cria o canal Android default com importância alta', async () => {
    await registerExpoPush([casa]);
    expect(h.channel).toHaveBeenCalledWith('default', expect.objectContaining({ importance: 4 }));
  });
});

describe('openFromNotification', () => {
  it('abre a conversa da sessão', () => {
    openFromNotification({ server: 'casa', session: 'minha sessão' }, [casa]);
    expect(h.push).toHaveBeenCalledWith({ pathname: '/s/[server]/[name]', params: { server: 'casa', name: 'minha sessão' } });
  });

  it('a carga da conversa começa antes de a tela entrar', () => {
    const order: string[] = [];
    setChatPreopener((server, name) => { order.push(`${server}/${name}`); });
    h.push.mockImplementationOnce(() => { order.push('push'); });
    openFromNotification({ server: 'casa', session: 'x' }, [casa]);
    expect(order).toEqual(['casa/x', 'push']);
    setChatPreopener(() => {});
  });

  it('push da lista agregada abre a lista', () => {
    openFromNotification({ server: 'casa' }, [casa]);
    expect(h.push).toHaveBeenCalledWith('/');
  });

  it('servidor fora da lista do aparelho abre a lista', () => {
    openFromNotification({ server: 'outro', session: 'x' }, [casa]);
    expect(h.push).toHaveBeenCalledWith('/');
  });

  it('rascunho de WhatsApp abre a folha dele na lista', () => {
    openWhatsAppDraft(null);
    openFromNotification({ server_id: 'casa', whatsapp_draft_id: 'd1' }, [casa]);
    expect(useWhatsAppTarget.getState().target).toEqual({ serverId: 'casa', draftId: 'd1' });
    expect(h.push).toHaveBeenCalledWith('/');
    openWhatsAppDraft(null);
  });

  it('aviso do Assistente abre a conversa dele pela máquina que avisou', () => {
    openFromNotification({ server_id: 'casa', assistant_message_id: 'm1' }, [casa]);
    expect(h.push).toHaveBeenCalledWith({ pathname: '/assistant', params: { server: 'casa', talk: '1' } });
  });

  it('fim da rodada da bancada abre a página da bancada da máquina que avisou', () => {
    openFromNotification({ server: 'casa', server_id: 'casa', bench_run_id: 'r-1' }, [casa]);
    expect(h.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa' } });
    h.push.mockReset();
    openFromNotification({ server: 'outro', server_id: 'outro', bench_run_id: 'r-1' }, [casa]);
    expect(h.push).toHaveBeenCalledWith('/');
  });

  it('fim do modo noite abre o relatório daquela noite', () => {
    openFromNotification({ server: 'casa', server_id: 'casa', night_report_id: 'n-1' }, [casa]);
    expect(h.push).toHaveBeenCalledWith({ pathname: '/night-report', params: { id: 'n-1' } });
    h.push.mockReset();
    openFromNotification({ server: 'outro', server_id: 'outro', night_report_id: 'n-1' }, [casa]);
    expect(h.push).toHaveBeenCalledWith('/');
  });

  it('rascunho de máquina fora da lista do aparelho não abre folha', () => {
    openWhatsAppDraft(null);
    openFromNotification({ server_id: 'outro', whatsapp_draft_id: 'd1' }, [casa]);
    expect(useWhatsAppTarget.getState().target).toBeNull();
    expect(h.push).toHaveBeenCalledWith('/');
  });
});

describe('permissão liberada nos ajustes', () => {
  it('registra de novo ao voltar quando a última tentativa foi negada', async () => {
    h.permission = 'denied';
    await registerExpoPush([casa]);
    h.permission = 'granted';
    expect(await retryExpoPushIfDenied([casa])).toBe('registered');
    expect(h.subscribe).toHaveBeenCalledWith(casa, 'ExponentPushToken[abc]', 'pt');
  });

  it('permissão ainda negada na volta não pergunta de novo', async () => {
    h.permission = 'denied';
    await registerExpoPush([casa]);
    h.request.mockClear();
    h.channel.mockClear();
    expect(await retryExpoPushIfDenied([casa])).toBe('denied');
    expect(h.request).not.toHaveBeenCalled();
    expect(h.channel).not.toHaveBeenCalled();
    expect(h.getToken).not.toHaveBeenCalled();
  });

  it('tenta de novo na volta quando o token não veio', async () => {
    h.getToken.mockRejectedValueOnce(new Error('FIS_AUTH_ERROR'));
    await expect(registerExpoPush([casa])).rejects.toThrow('FIS_AUTH_ERROR');
    expect(await retryExpoPushIfDenied([casa])).toBe('registered');
  });

  it('tenta de novo na volta quando nenhum servidor aceitou', async () => {
    h.subscribe.mockRejectedValueOnce(new Error('500'));
    expect(await registerExpoPush([casa])).toBe('failed');
    expect(await retryExpoPushIfDenied([casa])).toBe('registered');
  });

  it('não registra de novo quando a última tentativa deu certo', async () => {
    await registerExpoPush([casa]);
    h.subscribe.mockClear();
    expect(await retryExpoPushIfDenied([casa])).toBeNull();
    expect(h.subscribe).not.toHaveBeenCalled();
  });
});

describe('installNotificationHandler', () => {
  it('instala uma vez só, com banner, lista e som', async () => {
    installNotificationHandler();
    installNotificationHandler();
    expect(h.handler).toHaveBeenCalledTimes(1);
    const behavior = await h.handler.mock.calls[0][0].handleNotification();
    expect(behavior).toMatchObject({ shouldShowBanner: true, shouldShowList: true, shouldPlaySound: true });
  });
});

describe('handleNotificationResponse', () => {
  const response = (actionIdentifier: string) => ({
    actionIdentifier, notification: { request: { content: { data: { server: 'casa', session: 's1' } } } },
  });

  it('ignora ação que não é o toque padrão', () => {
    handleNotificationResponse(response('reply') as never, [casa]);
    expect(h.push).not.toHaveBeenCalled();
    expect(h.clear).not.toHaveBeenCalled();
  });

  it('navega e limpa a última resposta para não abrir duas vezes', () => {
    handleNotificationResponse(response('default-action') as never, [casa]);
    expect(h.push).toHaveBeenCalledTimes(1);
    expect(h.clear).toHaveBeenCalledTimes(1);
  });
});

describe('pushRegistrationKey', () => {
  it('muda com idioma, nome e conjunto de servidores', () => {
    const base = pushRegistrationKey([casa, work], 'pt');
    expect(pushRegistrationKey([casa, work], 'pt')).toBe(base);
    expect(pushRegistrationKey([casa, work], 'en')).not.toBe(base);
    expect(pushRegistrationKey([{ ...casa, label: 'Casa nova' }, work], 'pt')).not.toBe(base);
    expect(pushRegistrationKey([casa], 'pt')).not.toBe(base);
  });

  it('sem servidor para registrar, chave vazia', () => {
    expect(pushRegistrationKey([], 'pt')).toBe('');
    expect(pushRegistrationKey([{ ...casa, invite: true }], 'pt')).toBe('');
  });
});
