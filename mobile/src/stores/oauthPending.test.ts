import { beforeEach, describe, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

const { memory, finish, diag, store } = vi.hoisted(() => ({
  memory: new Map<string, string>(), finish: vi.fn(), diag: vi.fn(), store: { broken: false },
}));
vi.mock('@hangar/core', () => ({ finishIntegrationOAuth: finish, integrationFailureText: () => undefined, registrarDiag: diag }));
vi.mock('./prefs', () => ({ prefs: {
  getString: (key: string) => memory.get(key),
  set: (key: string, value: string) => { if (store.broken) throw new Error('disk full'); memory.set(key, value); },
} }));
const KEY = 'integrations.oauthPending';
const codes = () => diag.mock.calls.map(([event]) => event.codigo);

const authorize = (state: string) => `https://slack.com/oauth/v2/authorize?client_id=1&state=${state}`;
const home = { id: 'home', label: 'Casa', baseUrl: 'https://home.test', token: 'segredo' };
const work = { id: 'work', label: 'Trabalho', baseUrl: 'https://work.test', token: 'outro' };

describe('logins pendentes do celular', () => {
  beforeEach(() => { memory.clear(); finish.mockReset(); diag.mockReset(); store.broken = false; vi.resetModules(); });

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

  it('endereço sem state não guarda nada e fica no diagnóstico', async () => {
    const { rememberPendingOAuth } = await import('./oauthPending');
    rememberPendingOAuth('https://slack.com/oauth/v2/authorize?client_id=1', home, 0);
    expect(memory.size).toBe(0);
    expect(codes()).toEqual(['state_missing']);
  });

  it.each([['null'], ['[1]'], ['"x"'], ['{quebrado']])('gravação estragada (%s) é descartada sem impedir o login novo', async (raw) => {
    memory.set(KEY, raw);
    const { rememberPendingOAuth, takePendingOAuth } = await import('./oauthPending');
    expect(() => rememberPendingOAuth(authorize('s1'), home, 1_000)).not.toThrow();
    expect(takePendingOAuth('s1', 2_000)).toBe('home');
    expect(codes()).toContain('pending_corrupt');
  });

  it('entrada sem o formato certo some e as boas ficam', async () => {
    memory.set(KEY, JSON.stringify({ bad: { serverId: 'home' }, nul: null, ok: { serverId: 'work', at: 500 } }));
    const { rememberPendingOAuth, takePendingOAuth } = await import('./oauthPending');
    expect(() => rememberPendingOAuth(authorize('s1'), home, 1_000)).not.toThrow();
    expect(takePendingOAuth('ok', 2_000)).toBe('work');
    expect(takePendingOAuth('bad', 2_000)).toBeNull();
    expect(codes()).toContain('pending_corrupt');
  });

  it('falha ao gravar não derruba quem abre o navegador e fica no diagnóstico', async () => {
    store.broken = true;
    const { rememberPendingOAuth } = await import('./oauthPending');
    expect(() => rememberPendingOAuth(authorize('s1'), home, 0)).not.toThrow();
    expect(codes()).toEqual(['save_failed']);
  });

  it('servidor que não confirma o login: motivo traduzido, nunca o identificador', async () => {
    const { finishPendingOAuth, rememberPendingOAuth } = await import('./oauthPending');
    rememberPendingOAuth(authorize('s1'), work, 0);
    finish.mockResolvedValueOnce(false);
    await expect(finishPendingOAuth({ state: 's1', code: 'c1' }, [work], 1_000))
      .resolves.toEqual({ kind: 'failed', reason: m.mobile_machines_invalid_response() });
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
    let answer!: (ok: boolean) => void;
    finish.mockReturnValueOnce(new Promise<boolean>((resolve) => { answer = resolve; }))
      .mockRejectedValueOnce(new Error('400: invalid_grant'));
    await finishPendingOAuth({ state: 'inventado', code: 'c1' }, [work], 1_000);
    expect(heard).not.toHaveBeenCalled();
    const ok = finishPendingOAuth({ state: 's-ok', code: 'c1' }, [work], 1_000);
    for (let turn = 0; turn < 10; turn += 1) await Promise.resolve();
    expect(heard).not.toHaveBeenCalled();
    answer(true);
    await ok;
    expect(heard.mock.calls).toEqual([['work']]);
    await finishPendingOAuth({ state: 's-bad', code: 'c1' }, [work], 1_000);
    expect(heard.mock.calls).toEqual([['work'], ['work']]);
    stop();
    rememberPendingOAuth(authorize('s-late'), work, 0);
    finish.mockResolvedValueOnce(true);
    await finishPendingOAuth({ state: 's-late', code: 'c1' }, [work], 1_000);
    expect(heard).toHaveBeenCalledTimes(2);
  });
});
