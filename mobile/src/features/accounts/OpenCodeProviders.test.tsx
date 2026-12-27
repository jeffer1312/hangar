// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { OpenCodeProvider } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { OpenCodeProviderSheet, type OpenCodeTarget } from './OpenCodeProviders';

const calls = vi.hoisted(() => ({ list: vi.fn(), key: vi.fn(), start: vi.fn(), read: vi.fn(), finish: vi.fn(), cancel: vi.fn(), open: vi.fn(),
  changed: vi.fn(), closed: vi.fn(), agents: vi.fn() }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(),
  getOpenCodeProviders: calls.list, connectOpenCodeKey: calls.key, startOpenCodeLogin: calls.start, getOpenCodeLogin: calls.read,
  finishOpenCodeLogin: calls.finish, cancelOpenCodeLogin: calls.cancel }));
vi.mock('expo-linking', () => ({ openURL: calls.open }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: ReactNode }) => createElement('div', null, children) }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => createElement('div', null, children) }));
vi.mock('react-native', async (original) => ({ ...await original<typeof import('react-native')>(),
  TextInput: (props: { value?: string; accessibilityLabel?: string; onChangeText?: (value: string) => void }) => createElement('textarea', {
    value: props.value, 'aria-label': props.accessibilityLabel,
    onInput: (event: { currentTarget: { value: string } }) => props.onChangeText?.(event.currentTarget.value) }) }));
Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });

const server = { id: 'b', label: 'B', baseUrl: 'https://b.local', token: 'test' };
const key = { type: 'key' as const, id: null, label: null, fields: [] };
const oauth = { type: 'oauth' as const, id: 'chatgpt', label: 'Entrar com ChatGPT', fields: [] };
const provider = (id: string, methods: OpenCodeProvider['methods'], connections: OpenCodeProvider['connections'] = []): OpenCodeProvider =>
  ({ id, name: id.toUpperCase(), popular: false, methods, connections });
const attempt = { done: false as const, kind: 'oauth' as const, attempt: 'a1', url: 'https://auth.example/login', instructions: null, code: false, paste: true, notice: null };

let root: Root | null = null;
beforeEach(() => {
  vi.useFakeTimers();
  for (const call of Object.values(calls)) call.mockReset();
  calls.list.mockResolvedValue({ installed: true, providers: [provider('groq', [key]), provider('openai', [oauth, key])] });
  calls.key.mockResolvedValue({ ok: true }); calls.start.mockResolvedValue(attempt); calls.read.mockResolvedValue({ status: 'pending', message: null });
  calls.finish.mockResolvedValue({ ok: true }); calls.cancel.mockResolvedValue({ ok: true }); calls.open.mockResolvedValue(true);
});
afterEach(async () => { if (root) await act(async () => root!.unmount()); root = null; vi.useRealTimers(); });

async function show(target: OpenCodeTarget = {}) {
  const container = document.createElement('div');
  root = createRoot(container);
  await act(async () => root!.render(createElement(OpenCodeProviderSheet, { server, target, onChanged: calls.changed, onClose: calls.closed, onOpenAgents: calls.agents })));
  return container;
}
const press = (container: HTMLElement, label: string) => act(async () => {
  const found = [...container.querySelectorAll<HTMLElement>('button')].find((node) => node.getAttribute('aria-label') === label);
  expect(found, label).toBeTruthy();
  found!.click();
});
const type = (container: HTMLElement, label: string, value: string) => act(async () => {
  const input = container.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`);
  expect(input, label).toBeTruthy();
  input!.value = value;
  input!.dispatchEvent(new Event('input', { bubbles: true }));
});
const tick = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

it('provedor com uma forma só vai direto à chave, e conectar fecha a folha', async () => {
  const view = await show();
  await press(view, m.opencode_providers_connect_title({ name: 'GROQ' }));
  await press(view, m.opencode_providers_connect());
  expect(calls.key).not.toHaveBeenCalled();
  expect(view.querySelector('[role="alert"]')).toBeTruthy();
  await type(view, m.opencode_providers_key_label(), ' chave-de-teste ');
  await press(view, m.opencode_providers_connect());
  expect(calls.key).toHaveBeenCalledWith(server, 'groq', { key: 'chave-de-teste', answer: {}, replace: undefined });
  expect(calls.changed).toHaveBeenCalled();
  expect(calls.closed).toHaveBeenCalled();
});

it('trocar a chave abre no campo e diz qual ela substitui', async () => {
  const connection = { id: 'crd_1', type: 'key' as const, label: 'k', problem: null };
  calls.list.mockResolvedValue({ installed: true, providers: [provider('openai', [oauth, key], [connection])] });
  const view = await show({ provider: 'openai', connection });
  await type(view, m.opencode_providers_key_label(), 'nova');
  await press(view, m.opencode_providers_connect());
  expect(calls.key).toHaveBeenCalledWith(server, 'openai', { key: 'nova', answer: {}, replace: 'crd_1' });
});

it('login abre o navegador, aceita o endereço colado e fecha quando o OpenCode confirma', async () => {
  const view = await show();
  await press(view, m.opencode_providers_connect_title({ name: 'OPENAI' }));
  await press(view, m.opencode_providers_sign_in());
  expect(calls.start).toHaveBeenCalledWith(server, 'openai', { method: 'chatgpt', answer: {} });
  expect(calls.open).toHaveBeenCalledWith(attempt.url);
  await type(view, m.opencode_providers_paste(), 'https://localhost/fim');
  await press(view, m.opencode_providers_send_address());
  expect(calls.finish).toHaveBeenCalledWith(server, 'openai', 'oauth', 'a1', 'https://localhost/fim');
  await tick(1000);
  expect(calls.closed).not.toHaveBeenCalled();
  calls.read.mockResolvedValue({ status: 'complete', message: null });
  await tick(1000);
  expect(calls.closed).toHaveBeenCalled();
  expect(calls.cancel).not.toHaveBeenCalled();
});

it('login só com campo escondido começa direto, com o padrão dele', async () => {
  const hidden = { key: 'server', type: 'string' as const, hidden: true, default: 'https://conta.example' };
  calls.list.mockResolvedValue({ installed: true, providers: [provider('opencode', [{ ...oauth, fields: [hidden] }])] });
  const view = await show();
  await press(view, m.opencode_providers_connect_title({ name: 'OPENCODE' }));
  expect(calls.start).toHaveBeenCalledWith(server, 'opencode', { method: 'chatgpt', answer: { server: 'https://conta.example' } });
});

it('o que o programa do provedor escreve aparece enquanto o login espera', async () => {
  calls.list.mockResolvedValue({ installed: true, providers: [provider('empresa', [{ type: 'command', id: 'login', label: 'Log in', fields: [] }])] });
  calls.start.mockResolvedValue({ ...attempt, kind: 'command', url: null, paste: false });
  const view = await show();
  await press(view, m.opencode_providers_connect_title({ name: 'EMPRESA' }));
  calls.read.mockResolvedValue({ status: 'pending', message: 'digite ABCD-1234' });
  await tick(1000);
  expect(view.textContent).toContain('digite ABCD-1234');
});

it('provedor ligado só pela variável do servidor ainda aceita uma chave', async () => {
  const env = { id: null, type: 'env' as const, label: 'GROQ_API_KEY', problem: null };
  const stored = { id: 'crd_1', type: 'key' as const, label: 'k', problem: null };
  calls.list.mockResolvedValue({ installed: true, providers: [provider('groq', [key], [env]), provider('openai', [key], [stored])] });
  const view = await show();
  expect(view.querySelector(`[aria-label="${m.opencode_providers_connect_title({ name: 'OPENAI' })}"]`)).toBeNull();
  await press(view, m.opencode_providers_connect_title({ name: 'GROQ' }));
  await type(view, m.opencode_providers_key_label(), 'nova');
  await press(view, m.opencode_providers_connect());
  expect(calls.key).toHaveBeenCalledWith(server, 'groq', { key: 'nova', answer: {}, replace: undefined });
});

it('login que falhou mostra o motivo e para de perguntar', async () => {
  const view = await show();
  await press(view, m.opencode_providers_connect_title({ name: 'OPENAI' }));
  await press(view, m.opencode_providers_sign_in());
  calls.read.mockResolvedValue({ status: 'failed', message: 'acesso negado' });
  await tick(1000);
  expect(view.querySelector('[role="alert"]')?.textContent).toContain('acesso negado');
  const asked = calls.read.mock.calls.length;
  await tick(5000);
  expect(calls.read).toHaveBeenCalledTimes(asked);
});

it('login recusado mostra o motivo e o botão para tentar de novo, sem a lista inteira', async () => {
  calls.list.mockResolvedValue({ installed: true, providers: [provider('xai', [oauth]), provider('groq', [key])] });
  calls.start.mockRejectedValueOnce(new Error('fora do ar'));
  const view = await show();
  await press(view, m.opencode_providers_connect_title({ name: 'XAI' }));
  expect(view.querySelector('[role="alert"]')?.textContent).toContain('fora do ar');
  expect(view.textContent).not.toContain('GROQ');
  await press(view, m.opencode_providers_sign_in());
  expect(calls.start).toHaveBeenCalledTimes(2);
});

it('login que falha com o código a caminho devolve os botões', async () => {
  calls.finish.mockReturnValue(new Promise(() => {}));
  const view = await show();
  await press(view, m.opencode_providers_connect_title({ name: 'OPENAI' }));
  await press(view, m.opencode_providers_sign_in());
  await type(view, m.opencode_providers_paste(), 'errado');
  await press(view, m.opencode_providers_send_address());
  calls.read.mockResolvedValue({ status: 'failed', message: null });
  await tick(1000);
  await press(view, m.opencode_providers_sign_in());
  expect(calls.start).toHaveBeenCalledTimes(2);
});

it('leitura do andamento que falha não vira erro na tela, e a seguinte vê o login acabar', async () => {
  const view = await show();
  await press(view, m.opencode_providers_connect_title({ name: 'OPENAI' }));
  await press(view, m.opencode_providers_sign_in());
  calls.read.mockRejectedValueOnce(new Error('sem rede'));
  await tick(1000);
  expect(view.textContent).not.toContain('sem rede');
  expect(calls.closed).not.toHaveBeenCalled();
  calls.read.mockResolvedValue({ status: 'complete', message: null });
  await tick(3000);
  expect(calls.closed).toHaveBeenCalled();
});

it('chave nova gravada com a antiga ainda lá fecha a folha e avisa na tela de Contas', async () => {
  const connection = { id: 'crd_1', type: 'key' as const, label: 'k', problem: null };
  calls.list.mockResolvedValue({ installed: true, providers: [provider('openai', [key], [connection])] });
  calls.key.mockRejectedValue(Object.assign(new Error('a antiga ficou'), { code: 'opencode_old_key_kept' }));
  const view = await show({ provider: 'openai', connection });
  await type(view, m.opencode_providers_key_label(), 'nova');
  await press(view, m.opencode_providers_connect());
  expect(calls.changed).toHaveBeenCalledWith('a antiga ficou');
  expect(calls.closed).toHaveBeenCalled();
});

it('recusa que chega com a folha fechada vai para a tela de Contas', async () => {
  let refuse: (error: Error) => void = () => {};
  calls.key.mockReturnValue(new Promise((_, reject) => { refuse = reject; }));
  const view = await show();
  await press(view, m.opencode_providers_connect_title({ name: 'GROQ' }));
  await type(view, m.opencode_providers_key_label(), 'nova');
  await press(view, m.opencode_providers_connect());
  await act(async () => root!.unmount());
  root = null;
  await act(async () => { refuse(new Error('chave recusada')); });
  expect(calls.changed).toHaveBeenCalledWith('chave recusada');
});

it('chave de outro provedor não substitui a da linha que abriu a folha', async () => {
  const connection = { id: 'crd_1', type: 'oauth' as const, label: 'k', problem: 'entre de novo' };
  calls.list.mockResolvedValue({ installed: true, providers: [provider('groq', [key])] });
  const view = await show({ provider: 'openai', connection });
  await press(view, m.opencode_providers_connect_title({ name: 'GROQ' }));
  await type(view, m.opencode_providers_key_label(), 'nova');
  await press(view, m.opencode_providers_connect());
  expect(calls.key).toHaveBeenCalledWith(server, 'groq', { key: 'nova', answer: {}, replace: undefined });
});

it('fechar a folha com o login aberto cancela a tentativa no servidor', async () => {
  const view = await show();
  await press(view, m.opencode_providers_connect_title({ name: 'OPENAI' }));
  await press(view, m.opencode_providers_sign_in());
  await act(async () => root!.unmount());
  root = null;
  expect(calls.cancel).toHaveBeenCalledWith(server, 'openai', 'oauth', 'a1');
});

it('sem o OpenCode instalado, leva à tela Agentes', async () => {
  calls.list.mockResolvedValue({ installed: false, providers: [] });
  const view = await show();
  await press(view, m.opencode_providers_open_agents());
  expect(calls.agents).toHaveBeenCalled();
});
