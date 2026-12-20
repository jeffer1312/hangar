// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Server, VaultStatus } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const calls = vi.hoisted(() => ({
  status: vi.fn(), entries: vi.fn(), peers: vi.fn(), restore: vi.fn(), recovery: vi.fn(), config: vi.fn(), toastOk: vi.fn(),
  entrySheet: vi.fn(),
}));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getVaultStatus: calls.status,
  listVaultEntries: calls.entries,
  listVaultPeers: calls.peers,
  restoreVault: calls.restore,
  setVaultRecovery: calls.recovery,
  putVaultConfig: calls.config,
}));
vi.mock('../../stores/servers', () => ({
  useServers: Object.assign((selector: (s: { active: () => Server }) => unknown) => selector({ active: () => a }),
    { getState: () => ({ servers: [a] }) }),
}));
vi.mock('expo-router', () => ({ Stack: { Screen: () => null } }));
vi.mock('./VaultEntrySheet', () => ({ VaultEntrySheet: (props: { onChanged: () => void }) => { calls.entrySheet(props); return null; } }));
vi.mock('../config/Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: ReactNode }) => createElement('section', { 'data-sheet': true }, children) }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => children }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));vi.mock('../../ui/Toast', () => ({ toast: { ok: calls.toastOk, erro: vi.fn() } }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: () => {}, success: () => {}, error: () => {} } }));

import Cofre from '../../../app/config/cofre';

const owner = { role: 'owner', state: 'open', owner: 'a' } as VaultStatus;
const roots = new Set<Root>();
async function mount() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  await act(async () => root.render(createElement(Cofre)));
  return container;
}
async function unmountAll() {
  for (const root of roots) await act(async () => root.unmount());
  roots.clear();
}
const buttons = (c: HTMLElement, label: string) => [...c.querySelectorAll<HTMLButtonElement>(`[aria-label="${label}"]`)];
const field = (c: HTMLElement, label: string) => c.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`)!;
async function type(c: HTMLElement, label: string, value: string) {
  await act(async () => {
    const input = field(c, label);
    input.value = value;
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

beforeEach(() => {
  vi.resetAllMocks();
  calls.status.mockResolvedValue(owner);
  calls.entries.mockResolvedValue([]);
  calls.peers.mockResolvedValue([{ id: 'vps', base_url: 'https://vps.test' }]);
});
afterEach(unmountAll);

describe('Cofre: sair e voltar', () => {
  it('a restauração segue com a tela fechada; o erro e a máquina dona digitada voltam, a senha não', async () => {
    let fail: (e: Error) => void = () => {};
    calls.restore.mockReturnValue(new Promise((_, reject) => { fail = reject; }));
    const first = await mount();
    await act(async () => buttons(first, m.vault_app_restore())[0]!.click());
    await act(async () => buttons(first, 'vps')[0]!.click());
    await type(first, m.vault_app_restore_owner(), 'casa-velha');
    await type(first, m.vault_app_recovery_password(), 'senha-de-recuperacao');
    await act(async () => buttons(first, m.vault_app_restore()).at(-1)!.click());
    expect(calls.restore).toHaveBeenCalledWith(a, 'senha-de-recuperacao', 'vps', 'casa-velha');
    await unmountAll();

    // Voltou com o pedido em curso: a folha continua aberta, mostrando o andamento.
    const during = await mount();
    expect(during.textContent).toContain(m.vault_app_restoring());
    await unmountAll();

    await act(async () => fail(new Error('cópia corrompida')));
    const back = await mount();
    expect(back.querySelector('[data-sheet]')?.textContent).toContain('cópia corrompida');
    expect(field(back, m.vault_app_restore_owner()).value).toBe('casa-velha');
    expect(field(back, m.vault_app_recovery_password()).value).toBe('');
  });

  it('a senha de recuperação gravada com a tela fechada fecha a folha e avisa', async () => {
    let finish: () => void = () => {};
    calls.recovery.mockReturnValue(new Promise<void>((resolve) => { finish = resolve; }));
    const first = await mount();
    await act(async () => buttons(first, m.vault_app_recovery_title())[0]!.click());
    await type(first, m.vault_app_recovery_password(), 'uma-senha-bem-longa');
    await type(first, m.vault_app_recovery_confirm(), 'uma-senha-bem-longa');
    await act(async () => buttons(first, m.vault_app_save())[0]!.click());
    await unmountAll();

    await act(async () => finish());
    expect(calls.toastOk).toHaveBeenCalledWith(m.vault_app_recovery_saved());
    const back = await mount();
    expect(back.querySelector('[data-sheet]')).toBeNull();
  });

  it('fechar a folha sem nada em curso faz a próxima abrir sem o erro de antes', async () => {
    calls.restore.mockRejectedValue(new Error('cópia corrompida'));
    const page = await mount();
    await act(async () => buttons(page, m.vault_app_restore())[0]!.click());
    await act(async () => buttons(page, 'vps')[0]!.click());
    await type(page, m.vault_app_recovery_password(), 'senha-de-recuperacao');
    await act(async () => buttons(page, m.vault_app_restore()).at(-1)!.click());
    expect(page.querySelector('[data-sheet]')?.textContent).toContain('cópia corrompida');
    await act(async () => buttons(page, m.sessao_fechar())[0]!.click());
    expect(page.querySelector('[data-sheet]')).toBeNull();

    await act(async () => buttons(page, m.vault_app_restore())[0]!.click());
    expect(page.querySelector('[data-sheet]')?.textContent).not.toContain('cópia corrompida');
  });

  it('a senha de recuperação gravada com outra folha aberta não fecha a outra', async () => {
    let finish: () => void = () => {};
    calls.recovery.mockReturnValue(new Promise<void>((resolve) => { finish = resolve; }));
    const page = await mount();
    await act(async () => buttons(page, m.vault_app_recovery_title())[0]!.click());
    await type(page, m.vault_app_recovery_password(), 'uma-senha-bem-longa');
    await type(page, m.vault_app_recovery_confirm(), 'uma-senha-bem-longa');
    await act(async () => buttons(page, m.vault_app_save())[0]!.click());
    await act(async () => buttons(page, m.sessao_fechar())[0]!.click());
    await act(async () => buttons(page, m.vault_app_backup_peer())[0]!.click());
    expect(page.querySelector('[data-sheet]')?.textContent).toContain(m.vault_app_backup_peer_help());

    await act(async () => finish());
    expect(calls.toastOk).toHaveBeenCalledWith(m.vault_app_recovery_saved());
    expect(page.querySelector('[data-sheet]')?.textContent).toContain(m.vault_app_backup_peer_help());
  });

  it('a releitura pedida por uma gravação de antes da saída libera a inclusão na volta', async () => {
    const first = await mount();
    await act(async () => buttons(first, m.vault_app_add())[0]!.click());
    const { onChanged } = calls.entrySheet.mock.calls.at(-1)![0] as { onChanged: () => void };
    await unmountAll();

    // A leitura da volta ainda não respondeu quando a gravação antiga termina e pede outra.
    let answer: (s: VaultStatus) => void = () => {};
    calls.status.mockReturnValueOnce(new Promise<VaultStatus>((resolve) => { answer = resolve; }));
    const back = await mount();
    expect(buttons(back, m.vault_app_add())).toHaveLength(0);
    await act(async () => onChanged());
    expect(buttons(back, m.vault_app_add())).toHaveLength(1);
    await act(async () => answer(owner));
  });
});
