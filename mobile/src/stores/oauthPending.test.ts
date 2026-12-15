import { beforeEach, describe, expect, it, vi } from 'vitest';

const { memory } = vi.hoisted(() => ({ memory: new Map<string, string>() }));
vi.mock('./prefs', () => ({ prefs: {
  getString: (key: string) => memory.get(key),
  set: (key: string, value: string) => { memory.set(key, value); },
} }));

const authorize = (state: string) => `https://slack.com/oauth/v2/authorize?client_id=1&state=${state}`;
const home = { id: 'home', label: 'Casa', baseUrl: 'https://home.test', token: 'segredo' };
const work = { id: 'work', label: 'Trabalho', baseUrl: 'https://work.test', token: 'outro' };

describe('logins pendentes do celular', () => {
  beforeEach(() => { memory.clear(); vi.resetModules(); });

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
});
