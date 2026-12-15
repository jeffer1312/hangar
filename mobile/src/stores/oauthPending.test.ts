import { beforeEach, describe, expect, it, vi } from 'vitest';

const { memory, finish } = vi.hoisted(() => ({ memory: new Map<string, string>(), finish: vi.fn() }));
vi.mock('@hangar/core', () => ({ finishIntegrationOAuth: finish, integrationFailureText: () => undefined }));
vi.mock('./prefs', () => ({ prefs: {
  getString: (key: string) => memory.get(key),
  set: (key: string, value: string) => { memory.set(key, value); },
} }));

const authorize = (state: string) => `https://slack.com/oauth/v2/authorize?client_id=1&state=${state}`;
const home = { id: 'home', label: 'Casa', baseUrl: 'https://home.test', token: 'segredo' };
const work = { id: 'work', label: 'Trabalho', baseUrl: 'https://work.test', token: 'outro' };

describe('logins pendentes do celular', () => {
  beforeEach(() => { memory.clear(); finish.mockReset(); vi.resetModules(); });

  it('o state volta ao servidor que começou o login, mesmo depois de o app reabrir', async () => {
    const { rememberPendingOAuth } = await import('./oauthPending');
    rememberPendingOAuth(authorize('s-home'), home, 1_000);
    rememberPendingOAuth(authorize('s-work'), work, 1_000);
    vi.resetModules();
    const { takePendingOAuth } = await import('./oauthPending');
    expect(takePendingOAuth('s-work', 2_000)).toBe('work');
    expect(takePendingOAuth('s-home', 2_000)).toBe('home');
  });

  it('não grava a senha do servidor no aparelho', async () => {
    const { rememberPendingOAuth } = await import('./oauthPending');
    rememberPendingOAuth(authorize('s1'), home, 1_000);
    expect([...memory.values()].join('')).not.toContain('segredo');
  });

  it('state usado, inventado ou vencido (600 s) não acha servidor', async () => {
    const { rememberPendingOAuth, takePendingOAuth } = await import('./oauthPending');
    rememberPendingOAuth(authorize('s1'), home, 0);
    rememberPendingOAuth(authorize('s2'), home, 0);
    expect(takePendingOAuth('s1', 599_000)).toBe('home');
    expect(takePendingOAuth('s1', 599_000)).toBeNull();
    expect(takePendingOAuth('inventado', 1_000)).toBeNull();
    expect(takePendingOAuth('s2', 601_000)).toBeNull();
  });

  it('endereço sem state não guarda nada', async () => {
    const { rememberPendingOAuth } = await import('./oauthPending');
    rememberPendingOAuth('https://slack.com/oauth/v2/authorize?client_id=1', home, 0);
    expect(memory.size).toBe(0);
  });
  it('o retorno vai ao servidor do login e devolve o resultado dele', async () => {
    const { finishPendingOAuth, rememberPendingOAuth } = await import('./oauthPending');
    rememberPendingOAuth(authorize('s-ok'), work, 0);
    rememberPendingOAuth(authorize('s-bad'), work, 0);
    finish.mockResolvedValueOnce(true).mockRejectedValueOnce(new Error('400: invalid_grant'));
    await expect(finishPendingOAuth({ state: 's-ok', code: 'c1' }, [home, work], 1_000)).resolves.toEqual({ kind: 'done' });
    expect(finish).toHaveBeenCalledWith(work, { state: 's-ok', code: 'c1' });
    await expect(finishPendingOAuth({ state: 's-bad', error: 'access_denied' }, [home, work], 1_000))
      .resolves.toEqual({ kind: 'failed', reason: '400: invalid_grant' });
  });

  it('state desconhecido ou servidor apagado: login expirado, sem chamar servidor nenhum', async () => {
    const { finishPendingOAuth, rememberPendingOAuth } = await import('./oauthPending');
    rememberPendingOAuth(authorize('s-gone'), work, 0);
    await expect(finishPendingOAuth({ state: 'inventado', code: 'c1' }, [home, work], 1_000)).resolves.toEqual({ kind: 'expired' });
    await expect(finishPendingOAuth({ state: 's-gone', code: 'c1' }, [home], 1_000)).resolves.toEqual({ kind: 'expired' });
    await expect(finishPendingOAuth({}, [home, work], 1_000)).resolves.toEqual({ kind: 'expired' });
    expect(finish).not.toHaveBeenCalled();
  });

  it('avisa quem mostra a lista, com o servidor que respondeu, e só então', async () => {
    const { finishPendingOAuth, onOAuthFinished, rememberPendingOAuth } = await import('./oauthPending');
    const heard = vi.fn();
    const stop = onOAuthFinished(heard);
    rememberPendingOAuth(authorize('s-ok'), work, 0);
    rememberPendingOAuth(authorize('s-bad'), work, 0);
    finish.mockResolvedValueOnce(true).mockRejectedValueOnce(new Error('400: invalid_grant'));
    await finishPendingOAuth({ state: 'inventado', code: 'c1' }, [work], 1_000);
    expect(heard).not.toHaveBeenCalled();
    await finishPendingOAuth({ state: 's-ok', code: 'c1' }, [work], 1_000);
    await finishPendingOAuth({ state: 's-bad', code: 'c1' }, [work], 1_000);
    expect(heard.mock.calls).toEqual([['work'], ['work']]);
    stop();
    rememberPendingOAuth(authorize('s-late'), work, 0);
    finish.mockResolvedValueOnce(true);
    await finishPendingOAuth({ state: 's-late', code: 'c1' }, [work], 1_000);
    expect(heard).toHaveBeenCalledTimes(2);
  });
});
