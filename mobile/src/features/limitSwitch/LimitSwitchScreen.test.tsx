// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Credencial, LimitSwitchConfig, Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const serverA: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };

const mocks = vi.hoisted(() => ({
  getLimitSwitchConfigForServer: vi.fn(),
  saveLimitSwitchConfigForServer: vi.fn(),
  getCredentialsForServer: vi.fn(),
  toastOk: vi.fn(),
  toastErro: vi.fn(),
  hapticSelection: vi.fn(),
  activeServer: null as Server | null,
  ready: true,
}));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getLimitSwitchConfigForServer: mocks.getLimitSwitchConfigForServer,
  saveLimitSwitchConfigForServer: mocks.saveLimitSwitchConfigForServer,
  getCredentialsForServer: mocks.getCredentialsForServer,
}));

vi.mock('../../stores/servers', () => ({
  useServers: (selector: (s: { active: () => Server | null; ready: boolean; activeId: string | null; servers: Server[] }) => unknown) =>
    selector({
      active: () => mocks.activeServer,
      ready: mocks.ready,
      activeId: mocks.activeServer?.id ?? null,
      servers: mocks.activeServer ? [mocks.activeServer] : [],
    }),
}));

vi.mock('expo-router', () => ({ Stack: { Screen: () => null } }));
vi.mock('../config/Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../config/SectionCard', () => ({
  SectionCard: ({ title, subtitle, children }: { title?: string; subtitle?: string; children?: ReactNode }) =>
    createElement('section', null, title ? createElement('h2', null, title) : null, subtitle ? createElement('p', null, subtitle) : null, children),
}));
vi.mock('../config/InfoNotice', () => ({ InfoNotice: ({ text }: { text: string }) => createElement('p', { 'data-info': true }, text) }));
vi.mock('../../ui/Icon', () => ({ Icon: ({ name }: { name: string }) => createElement('span', { 'data-icon': name }) }));
vi.mock('../../ui/ProviderGlyph', () => ({ ProviderGlyph: ({ provider }: { provider: string }) => createElement('span', { 'data-provider': provider }) }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: mocks.hapticSelection, success: vi.fn(), error: vi.fn() } }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: mocks.toastOk, erro: mocks.toastErro } }));
vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(),
  ActivityIndicator: () => createElement('div', { role: 'progressbar' }),
  Switch: ({ value, onValueChange, accessibilityLabel, disabled }: {
    value: boolean; onValueChange: (v: boolean) => void; accessibilityLabel: string; disabled?: boolean;
  }) => createElement('button', {
    role: 'switch',
    'aria-checked': value,
    'aria-label': accessibilityLabel,
    disabled,
    onClick: () => { if (!disabled) onValueChange(!value); },
  }),
  Pressable: ({ accessibilityLabel, accessibilityState, disabled, onPress, children }: {
    accessibilityLabel?: string; accessibilityState?: { disabled?: boolean }; disabled?: boolean; onPress?: () => void; children?: ReactNode;
  }) => createElement('button', {
    'aria-label': accessibilityLabel,
    disabled: disabled ?? accessibilityState?.disabled,
    onClick: () => { if (!disabled && onPress) onPress(); },
  }, children),
}));

import LimitSwitchScreen from './LimitSwitchScreen';

const defaultConfig: LimitSwitchConfig = {
  enabled: true,
  allow_cross_harness: true,
  harness_order: ['claude', 'antigravity', 'codex', 'kimi'],
  disabled_accounts: [],
};

const sampleCredentials: Credencial[] = [
  {
    id: 'claude:/home/u/.claude',
    tipo: 'claude',
    nome: 'Claude principal',
    nome_natural: '.claude',
    apelido: 'Principal',
    ativa: true,
    usos: ['claude_code'],
    login: { estado: 'ok', loggedIn: true },
    cota: { estado: 'lida', janelas: [{ rotulo: '5h', pct: 42 }, { rotulo: '7d', pct: 80 }] },
  },
  {
    id: 'antigravity:/home/u/.gemini',
    tipo: 'antigravity',
    nome: 'Google padrão',
    nome_natural: '.gemini',
    ativa: true,
    usos: ['antigravity'],
    login: { estado: 'ok', loggedIn: false },
    cota: null,
  },
  {
    id: 'codex:/home/u/.codex',
    tipo: 'codex',
    nome: 'Codex trabalho',
    nome_natural: '.codex',
    ativa: true,
    usos: ['codex'],
    login: { estado: 'ok', loggedIn: true },
    cota: { estado: 'indisponivel', janelas: [] },
  },
  {
    id: 'kimi:moonshot',
    tipo: 'chave',
    nome: 'Kimi Moonshot',
    nome_natural: 'moonshot',
    ativa: true,
    usos: ['kimi_cli'],
    login: null,
    cota: { estado: 'lida', janelas: [{ rotulo: '5h', pct: 15 }] },
  },
];

const roots = new Set<Root>();
async function mount() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  await act(async () => root.render(createElement(LimitSwitchScreen)));
  return container;
}

const byLabel = (c: HTMLElement, label: string) => c.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`);

beforeEach(() => {
  vi.resetAllMocks();
  mocks.activeServer = serverA;
  mocks.ready = true;
  mocks.getLimitSwitchConfigForServer.mockResolvedValue(defaultConfig);
  mocks.getCredentialsForServer.mockResolvedValue(sampleCredentials);
  mocks.saveLimitSwitchConfigForServer.mockImplementation(async (_s: Server, cfg: LimitSwitchConfig) => cfg);
});

afterEach(async () => {
  for (const root of roots) await act(async () => root.unmount());
  roots.clear();
});

describe('LimitSwitchScreen', () => {
  it('mostra carregamento enquanto busca configuração e contas', async () => {
    mocks.getLimitSwitchConfigForServer.mockReturnValue(new Promise(() => {}));
    const c = await mount();
    expect(c.querySelector('[role="progressbar"]')).not.toBeNull();
  });

  it('mostra aviso de servidor antigo quando GET devolve null (404 sem código)', async () => {
    mocks.getLimitSwitchConfigForServer.mockResolvedValue(null);
    const c = await mount();
    expect(c.textContent).toContain(m.limit_switch_server_old());
  });

  it('mostra erro ao carregar e permite tentar de novo', async () => {
    mocks.getLimitSwitchConfigForServer.mockRejectedValueOnce(new Error('servidor indisponível'));
    const c = await mount();
    expect(c.textContent).toContain(m.limit_switch_load_failed({ error: 'servidor indisponível' }));
    mocks.getLimitSwitchConfigForServer.mockResolvedValueOnce(defaultConfig);
    await act(async () => { byLabel(c, m.native_retry())!.click(); });
    expect(c.textContent).toContain(m.limit_switch_order_title());
  });

  it('mostra estado vazio quando não há contas configuradas', async () => {
    mocks.getCredentialsForServer.mockResolvedValue([]);
    const c = await mount();
    expect(c.textContent).toContain(m.limit_switch_accounts_empty());
  });

  it('exibe os 4 harnesses, status/cota das contas (incluindo Kimi sem login), reordena, alterna conta e salva', async () => {
    const c = await mount();
    expect(c.textContent).toContain(m.limit_switch_intro());
    expect(c.textContent).toContain('Principal');
    expect(c.textContent).toContain(m.limit_switch_account_quota_pct({ pct: 80 }));
    expect(c.textContent).toContain('Google padrão');
    expect(c.textContent).toContain(m.limit_switch_account_logged_out());
    expect(c.textContent).toContain('Codex trabalho');
    expect(c.textContent).toContain(m.limit_switch_account_no_quota());
    expect(c.textContent).toContain('Kimi Moonshot');
    expect(c.textContent).toContain(m.limit_switch_account_quota_pct({ pct: 15 }));

    // Reordenar: subir Antigravity para o primeiro lugar (troca com Claude)
    await act(async () => {
      byLabel(c, `${m.limit_switch_move_up()} Antigravity`)!.click();
    });

    // Alternar cross-harness para false
    await act(async () => {
      byLabel(c, m.limit_switch_cross_harness())!.click();
    });

    // Desabilitar a conta Kimi
    await act(async () => {
      byLabel(c, 'Kimi · Kimi Moonshot')!.click();
    });

    // Salvar
    await act(async () => {
      byLabel(c, m.native_save())!.click();
    });

    expect(mocks.saveLimitSwitchConfigForServer).toHaveBeenCalledWith(serverA, {
      enabled: true,
      allow_cross_harness: false,
      harness_order: ['antigravity', 'claude', 'codex', 'kimi'],
      disabled_accounts: ['kimi:moonshot'],
    });
    expect(mocks.toastOk).toHaveBeenCalledWith(m.limit_switch_saved());
  });

  it('mostra erro quando salvar falha', async () => {
    mocks.saveLimitSwitchConfigForServer.mockRejectedValueOnce(new Error('falha 422'));
    const c = await mount();
    await act(async () => { byLabel(c, m.limit_switch_enabled())!.click(); });
    await act(async () => { byLabel(c, m.native_save())!.click(); });
    expect(mocks.toastErro).toHaveBeenCalledWith(m.limit_switch_save_failed({ error: 'falha 422' }));
  });

  it('mostra erro na seção de contas quando listar credenciais falha e permite tentar de novo', async () => {
    mocks.getCredentialsForServer.mockRejectedValueOnce(new Error('credenciais fora do ar'));
    const c = await mount();
    expect(c.textContent).toContain(m.limit_switch_load_failed({ error: 'credenciais fora do ar' }));
    expect(c.textContent).not.toContain(m.limit_switch_accounts_empty());
    mocks.getCredentialsForServer.mockResolvedValueOnce(sampleCredentials);
    await act(async () => { byLabel(c, m.native_retry())!.click(); });
    expect(c.textContent).toContain('Principal');
  });

  it('tentar de novo nas contas relê só as credenciais e conserva o rascunho', async () => {
    mocks.getCredentialsForServer.mockRejectedValueOnce(new Error('credenciais fora do ar'));
    const c = await mount();
    await act(async () => { byLabel(c, m.limit_switch_enabled())!.click(); });
    expect(byLabel(c, m.limit_switch_enabled())!.getAttribute('aria-checked')).toBe('false');
    mocks.getCredentialsForServer.mockResolvedValueOnce(sampleCredentials);
    await act(async () => { byLabel(c, m.native_retry())!.click(); });
    expect(c.textContent).toContain('Principal');
    expect(byLabel(c, m.limit_switch_enabled())!.getAttribute('aria-checked')).toBe('false');
    expect(mocks.getLimitSwitchConfigForServer).toHaveBeenCalledOnce();
    expect(mocks.getCredentialsForServer).toHaveBeenCalledTimes(2);
    await act(async () => { byLabel(c, m.native_save())!.click(); });
    expect(mocks.saveLimitSwitchConfigForServer).toHaveBeenCalledWith(serverA, { ...defaultConfig, enabled: false });
  });
});
