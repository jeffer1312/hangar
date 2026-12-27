// @vitest-environment happy-dom
import { act, createElement, forwardRef, useImperativeHandle, useState, type ComponentProps, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { MoreSheet } from './MoreSheet';
import { _resetChatsForTests } from '../stores/chat';
import { useAparencia } from '../stores/aparencia';
import { useMods } from '../stores/mods';
import { useServers } from '../stores/servers';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const boundary = vi.hoisted(() => ({ push: vi.fn(), finishDismiss: null as (() => void) | null }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: boundary.push }) }));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {} }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, getNumber: () => undefined, getBoolean: () => undefined, set: () => {}, remove: () => {} }) }));
vi.mock('expo-blur', async () => ({ BlurView: (await import('react-native')).View }));
vi.mock('expo-glass-effect', async () => ({ GlassView: (await import('react-native')).View, isLiquidGlassAvailable: () => false }));
vi.mock('sonner-native', () => ({ toast: Object.assign(() => {}, { success: () => {}, error: () => {}, dismiss: () => {} }), Toaster: () => null }));
vi.mock('@lodev09/react-native-true-sheet', () => ({ TrueSheet: forwardRef(function NativeSheet({ children, onDidDismiss }: { children: ReactNode; onDidDismiss?: () => void }, ref) {
  const [visible, setVisible] = useState(false);
  useImperativeHandle(ref, () => ({ present: async () => { setVisible(true); }, dismiss: async () => { setVisible(false); } }));
  boundary.finishDismiss = () => { setVisible(false); onDidDismiss?.(); };
  return visible ? createElement('div', null, children) : null;
}) }));
vi.mock('react-native', async (original) => {
  const actual = await original<typeof import('react-native')>();
  return { ...actual, Pressable: ({ accessibilityState, ...props }: Record<string, unknown>) => createElement(actual.Pressable, props) };
});

const own = { id: 'own', label: 'owner-server', baseUrl: 'http://owner.test:8765', token: 'owner-token' };
const guest = { id: 'guest', label: 'guest-server', baseUrl: 'https://guest.ts.net:8443', token: 'guest-token', invite: true };
const removed = { ...own, id: 'removed', removed: true };
const roots: Root[] = [];

beforeEach(() => {
  boundary.push.mockReset();
  boundary.finishDismiss = null;
  useServers.setState({ servers: [own, guest, removed], activeId: guest.id, ready: true, vaultReadable: true, aviso: null });
  useMods.setState({ visible: false });
  useAparencia.setState({ hideTools: false });
  vi.stubGlobal('fetch', vi.fn(() => { throw new Error('unexpected-network'); }));
});
afterEach(async () => {
  await act(async () => { roots.splice(0).forEach(root => root.unmount()); });
  _resetChatsForTests();
  vi.unstubAllGlobals();
});

async function render(serverId: string, orq = false, name = 'conversation', provider?: string | null,
                      extra: Partial<ComponentProps<typeof MoreSheet>> = {}) {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  const onClose = vi.fn();
  function Host() {
    const [open, setOpen] = useState(true);
    return createElement(MoreSheet, { open, onClose: () => { onClose(); setOpen(false); }, serverId, name, orq, provider, ...extra });
  }
  await act(async () => { root.render(createElement(Host)); });
  const finishDismiss = boundary.finishDismiss!;
  return { container, onClose, finishDismiss: async () => { await act(async () => { finishDismiss(); }); } };
}

const byLabel = (container: HTMLElement, label: string) => container.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`);
/** Procura no menu e nas telas de dentro; quando acha, a tela dela fica aberta. */
async function find(container: HTMLElement, label: string) {
  if (byLabel(container, label)) return byLabel(container, label);
  for (const group of [m.chat_menu_team(), m.chat_menu_session()]) {
    const row = byLabel(container, group);
    if (!row) continue;
    await act(async () => { row.click(); });
    if (byLabel(container, label)) return byLabel(container, label);
    await act(async () => { byLabel(container, m.comum_voltar())!.click(); });
  }
  return null;
}
const shareButton = (container: HTMLElement) => find(container, m.compartilhar_menu());
const gitButton = (container: HTMLElement) => byLabel(container, m.sessao_git());

test('Codex espera o fechamento nativo e abre o destino uma única vez', async () => {
  const { container, onClose, finishDismiss } = await render(own.id, false, 'conversation', 'codex');
  const files = container.querySelector<HTMLButtonElement>(`[aria-label="${m.arq_aba()}"]`);
  expect(files).not.toBeNull();
  await act(async () => { files!.click(); });
  expect(onClose).toHaveBeenCalledExactlyOnceWith();
  expect(boundary.push).not.toHaveBeenCalled();

  await finishDismiss();
  expect(boundary.push).toHaveBeenCalledExactlyOnceWith('/s/own/conversation/files');
  await finishDismiss();
  expect(boundary.push).toHaveBeenCalledExactlyOnceWith('/s/own/conversation/files');
});

test('conversa só para acompanhar: o menu não traz nada que mexa na sessão', async () => {
  const { container } = await render(own.id, false, 'conversation', 'claude', { watchOnly: true, temPergunta: true });
  expect(container.querySelector(`[aria-label="${m.arq_aba()}"]`)).not.toBeNull();
  for (const label of [m.bastao_menu(), m.par_titulo(), m.compartilhar_menu(), m.askq_sua_resposta(), m.sessao_git(), m.term_titulo()]) {
    expect(await find(container, label), label).toBeNull();
  }
});

test('esconde o resumo das ferramentas ao fechar o menu, e o item passa a oferecer a volta', async () => {
  const item = (container: HTMLElement, label: string) => container.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`);
  const first = await render(own.id, false, 'conversation', 'claude', { watchOnly: true });
  await act(async () => { item(first.container, m.mobile_tools_hide())!.click(); });
  await first.finishDismiss();
  expect(useAparencia.getState().hideTools).toBe(true);
  expect(boundary.push).not.toHaveBeenCalled();

  const second = await render(own.id, false, 'conversation', 'claude');
  await act(async () => { item(second.container, m.mobile_tools_show())!.click(); });
  await second.finishDismiss();
  expect(useAparencia.getState().hideTools).toBe(false);
});

test('dispensar o menu sem escolher uma ação não abre outro destino', async () => {
  const { onClose, finishDismiss } = await render(own.id, false, 'conversation', 'codex');
  await finishDismiss();
  expect(onClose).toHaveBeenCalledExactlyOnceWith();
  expect(boundary.push).not.toHaveBeenCalled();
});

test('troca de conta: Claude no servidor próprio fecha o menu e abre a mesma conversa mesmo com convidado ativo', async () => {
  const { container, onClose, finishDismiss } = await render(own.id, false, 'same-conversation', 'claude');
  const account = await find(container, m.bastao_menu());
  expect(account, 'ação de continuar em outra conta').not.toBeNull();
  expect(account!.getAttribute('aria-description')).toBe(m.conta_mesma_conversa_sub());
  await act(async () => { account!.click(); });
  expect(onClose).toHaveBeenCalledExactlyOnceWith();
  await finishDismiss();
  expect(boundary.push).toHaveBeenCalledExactlyOnceWith('/s/own/same-conversation/account');
  expect(fetch).not.toHaveBeenCalled();
});

test.each([
  { kind: 'guest', serverId: guest.id, orq: false, provider: 'claude' },
  { kind: 'removed', serverId: removed.id, orq: false, provider: 'claude' },
  { kind: 'unknown-server', serverId: 'unknown', orq: false, provider: 'claude' },
  { kind: 'orq', serverId: own.id, orq: true, provider: 'claude' },
  { kind: 'codex', serverId: own.id, orq: false, provider: 'codex' },
  { kind: 'pi', serverId: own.id, orq: false, provider: 'pi' },
  { kind: 'omp', serverId: own.id, orq: false, provider: 'omp' },
  { kind: 'kimi', serverId: own.id, orq: false, provider: 'kimi' },
  { kind: 'unknown-provider', serverId: own.id, orq: false, provider: 'other' },
  { kind: 'null-provider', serverId: own.id, orq: false, provider: null },
  { kind: 'missing-provider', serverId: own.id, orq: false, provider: undefined },
])('troca de conta: não oferece ação para $kind mesmo com servidor próprio ativo', async ({ serverId, orq, provider }) => {
  useServers.setState({ activeId: own.id });
  const { container, onClose } = await render(serverId, orq, 'conversation', provider);
  expect(await find(container, m.bastao_menu())).toBeNull();
  expect(onClose).not.toHaveBeenCalled();
  expect(boundary.push).not.toHaveBeenCalled();
  expect(fetch).not.toHaveBeenCalled();
});

test.each([false, true])('git abre a rota da conversa e fecha o menu no servidor próprio, orq=%s', async orq => {
  const { container, onClose, finishDismiss } = await render(own.id, orq);
  const git = gitButton(container);
  expect(git).not.toBeNull();
  expect(git!.getAttribute('aria-description')).toBe(m.chat_acao_git_detalhe());
  await act(async () => { git!.click(); });
  expect(onClose).toHaveBeenCalledExactlyOnceWith();
  await finishDismiss();
  expect(boundary.push).toHaveBeenCalledExactlyOnceWith('/s/own/conversation/git');
  expect(fetch).not.toHaveBeenCalled();
});

test.each([guest.id, removed.id, 'unknown'])('git não aparece no servidor %s mesmo com servidor próprio ativo', async serverId => {
  useServers.setState({ activeId: own.id });
  const { container } = await render(serverId);
  expect(gitButton(container)).toBeNull();
});

test.each([
  { kind: 'normal', orq: false, name: 'conversation' },
  { kind: 'orq', orq: true, name: 'orq-run' },
])('Time do trabalho: dono da conversa $kind abre o editor no servidor explícito', async ({ orq, name }) => {
  const { container, onClose, finishDismiss } = await render(own.id, orq, name);
  const team = await find(container, m.orqcfg_aba_papeis());
  expect(team).not.toBeNull();
  await act(async () => { team!.click(); });
  expect(onClose).toHaveBeenCalledExactlyOnceWith();
  await finishDismiss();
  expect(boundary.push).toHaveBeenCalledExactlyOnceWith(`/s/own/${name}/orchestration-team`);
  expect(fetch).not.toHaveBeenCalled();
});

test.each([guest.id, removed.id, 'unknown'])('Time do trabalho: servidor %s não oferece editor em conversa normal nem orq', async serverId => {
  useServers.setState({ activeId: own.id });
  for (const orq of [false, true]) {
    const { container } = await render(serverId, orq);
    expect(await find(container, m.orqcfg_aba_papeis())).toBeNull();
  }
  expect(boundary.push).not.toHaveBeenCalled();
  expect(fetch).not.toHaveBeenCalled();
});

test('busca global fecha Mais e abre rota independente da sessão sem mudar ações existentes', async () => {
  const { container, onClose, finishDismiss } = await render(own.id);
  const search = container.querySelector<HTMLButtonElement>(`[aria-label="${m.switcher_buscar_conversas()}"]`);
  expect(search, 'ação de busca global').not.toBeNull();
  await act(async () => { search!.click(); });
  expect(onClose).toHaveBeenCalledExactlyOnceWith();
  expect(boundary.push).not.toHaveBeenCalled();
  await finishDismiss();
  expect(boundary.push).toHaveBeenCalledExactlyOnceWith('/search');
  expect(fetch).not.toHaveBeenCalled();
});

test('servidor próprio da conversa oferece compartilhar em Time e pareamento mesmo com convidado ativo', async () => {
  const { container, onClose, finishDismiss } = await render(own.id);
  const share = await shareButton(container);
  expect(share).not.toBeNull();
  expect(share!.textContent).toBe(m.compartilhar_menu());
  expect(byLabel(container, m.par_titulo())).not.toBeNull();
  expect(container.textContent).not.toContain(m.mobile_share_send_link());
  await act(async () => { share!.click(); });
  expect(onClose).toHaveBeenCalledExactlyOnceWith();
  await finishDismiss();
  expect(boundary.push).toHaveBeenCalledExactlyOnceWith('/s/own/conversation/share');
  expect(fetch).not.toHaveBeenCalled();
});

test.each([guest, removed])('servidor $id da conversa não oferece compartilhar com servidor próprio ativo', async server => {
  useServers.setState({ activeId: own.id });
  const { container } = await render(server.id);
  expect(container.querySelector(`[aria-label="${m.par_titulo()}"]`)).not.toBeNull();
  expect(await shareButton(container)).toBeNull();
});

test('conversa de orquestração em servidor próprio não oferece compartilhar', async () => {
  const { container } = await render(own.id, true);
  expect(container.querySelector(`[aria-label="${m.arq_aba()}"]`)).not.toBeNull();
  expect(await shareButton(container)).toBeNull();
});

test('orquestração abre seu painel no lugar de Atividade e sessão comum mantém Atividade', async () => {
  const { container, onClose, finishDismiss } = await render(own.id, true);
  const panel = container.querySelector<HTMLButtonElement>(`[aria-label="${m.orq_tab_title()}"]`);
  expect(panel).not.toBeNull();
  expect(container.querySelector(`[aria-label="${m.ctx_atividade()}"]`)).toBeNull();
  await act(async () => { panel!.click(); });
  expect(onClose).toHaveBeenCalledExactlyOnceWith();
  await finishDismiss();
  expect(boundary.push).toHaveBeenCalledExactlyOnceWith('/s/own/conversation/orchestration');

  boundary.push.mockClear();
  const normal = await render(own.id);
  expect(normal.container.querySelector(`[aria-label="${m.orq_tab_title()}"]`)).toBeNull();
  const activity = normal.container.querySelector<HTMLButtonElement>(`[aria-label="${m.ctx_atividade()}"]`);
  expect(activity).not.toBeNull();
  await act(async () => { activity!.click(); });
  expect(normal.onClose).toHaveBeenCalledExactlyOnceWith();
  await normal.finishDismiss();
  expect(boundary.push).toHaveBeenCalledExactlyOnceWith('/s/own/conversation/activity');
});

test.each([
  { semTerminal: true, label: () => m.modo_abrir_no_terminal(), sub: () => m.modo_abrir_no_terminal_detalhe() },
  { semTerminal: false, label: () => m.modo_continuar_sem_terminal(), sub: () => m.modo_continuar_sem_terminal_detalhe() },
])('troca de modo: semTerminal=$semTerminal mostra o destino e age só depois do fechamento', async ({ semTerminal, label, sub }) => {
  const onPress = vi.fn();
  const { container, onClose, finishDismiss } = await render(own.id, false, 'conversation', 'claude',
    { semTerminal, trocarModo: { bloqueado: false, onPress } });
  const item = await find(container, label());
  expect(item).not.toBeNull();
  expect(item!.getAttribute('aria-description')).toBe(sub());
  await act(async () => { item!.click(); });
  expect(onClose).toHaveBeenCalledExactlyOnceWith();
  expect(onPress).not.toHaveBeenCalled();
  await finishDismiss();
  expect(onPress).toHaveBeenCalledExactlyOnceWith();
  expect(boundary.push).not.toHaveBeenCalled();
  expect(fetch).not.toHaveBeenCalled();
});

test('troca de modo no OpenCode diz que só o terminal fecha', async () => {
  const { container } = await render(own.id, false, 'conversation', 'opencode',
    { semTerminal: false, trocarModo: { bloqueado: false, onPress: vi.fn() } });
  const item = await find(container, m.modo_continuar_sem_terminal());
  expect(item!.textContent).toContain(m.opencode_close_terminal_sub());
});

test('sessão ocupada: o motivo aparece uma vez para os dois itens, que não agem', async () => {
  const onPress = vi.fn();
  const { container, onClose } = await render(own.id, false, 'conversation', 'codex',
    { semTerminal: true, trocarModo: { bloqueado: true, onPress }, recarregar: { bloqueado: true, onPress } });
  const item = await find(container, m.modo_abrir_no_terminal());
  expect(container.textContent!.split(m.modo_so_ociosa())).toHaveLength(2);
  expect(item!.disabled).toBe(true);
  expect(byLabel(container, m.recarregar_sessao())!.disabled).toBe(true);
  await act(async () => { item!.click(); });
  expect(onClose).not.toHaveBeenCalled();
  expect(onPress).not.toHaveBeenCalled();
});

test('troca de modo: em andamento diz que está trocando, não que a sessão está ocupada', async () => {
  const { container } = await render(own.id, false, 'conversation', 'claude',
    { semTerminal: true, trocarModo: { bloqueado: true, trocando: true, onPress: vi.fn() } });
  const item = await find(container, m.modo_abrir_no_terminal());
  expect(item!.textContent).toContain(m.modo_trocando());
  expect(container.textContent).not.toContain(m.modo_so_ociosa());
});

test('troca de modo: sem a ação, em orquestração ou em servidor de convite não aparece', async () => {
  const onPress = vi.fn();
  const sem = await render(own.id, false, 'conversation', 'claude', { semTerminal: true });
  const orq = await render(own.id, true, 'orq-run', 'claude', { semTerminal: true, trocarModo: { bloqueado: false, onPress } });
  const convidado = await render(guest.id, false, 'conversation', 'claude', { semTerminal: true, trocarModo: { bloqueado: false, onPress } });
  for (const { container } of [sem, orq, convidado]) {
    expect(await find(container, m.modo_abrir_no_terminal())).toBeNull();
  }
});

test('servidor inexistente não oferece compartilhar', async () => {
  useServers.setState({ activeId: own.id });
  const { container } = await render('unknown');
  expect(container.querySelector(`[aria-label="${m.par_titulo()}"]`)).not.toBeNull();
  expect(await shareButton(container)).toBeNull();
});

test('Adicionar descrição só aparece com a ação e a chama depois do fechamento', async () => {
  const without = await render(own.id);
  expect(await find(without.container, m.session_description_add())).toBeNull();
  const onAddDescription = vi.fn();
  const { container, finishDismiss } = await render(own.id, false, 'conversation', null, { onAddDescription });
  const add = await find(container, m.session_description_add());
  expect(add).not.toBeNull();
  await act(async () => { add!.click(); });
  expect(onAddDescription).not.toHaveBeenCalled();
  await finishDismiss();
  expect(onAddDescription).toHaveBeenCalledOnce();
  expect(boundary.push).not.toHaveBeenCalled();
});

test('mudar de máquina aparece só com outra máquina do dono no app e abre a folha da sessão', async () => {
  const alone = await render(own.id);
  expect(await find(alone.container, m.machine_move_title())).toBeNull();
  useServers.setState({ servers: [own, guest, removed, { id: 'nb', label: 'notebook', baseUrl: 'http://nb.test:8765', token: 'nb-token' }] });
  const { container, finishDismiss } = await render(own.id);
  const move = await find(container, m.machine_move_title());
  await act(async () => { move!.click(); });
  await finishDismiss();
  expect(boundary.push).toHaveBeenCalledExactlyOnceWith('/s/own/conversation/machine-move');
  const asGuest = await render(guest.id);
  expect(await find(asGuest.container, m.machine_move_title())).toBeNull();
});

test('"Sua resposta" reabre a folha da pergunta pendente pelo store, sem empurrar a rota sozinho', async () => {
  const { chatStore } = await import('../stores/chat');
  const chat = chatStore(own.id, 'conversation');
  const pending = { provider: 'antigravity' as const, interaction_id: 'i1',
    questions: [{ id: 'q1', header: '', question: 'Cor?', multiSelect: false, options: [{ label: 'Azul', description: '' }] }] };
  chat.use.setState({ askPayload: pending, askOpen: false });
  const { container, finishDismiss } = await render(own.id, false, 'conversation', 'antigravity', { temPergunta: true });
  const answer = container.querySelector<HTMLButtonElement>(`[aria-label="${m.askq_sua_resposta()}"]`);
  expect(answer).not.toBeNull();
  await act(async () => { answer!.click(); });
  await finishDismiss();
  expect(chat.use.getState().askOpen).toBe(true);
  expect(chat.use.getState().askPayload).toBe(pending);
  expect(boundary.push).not.toHaveBeenCalled();
});

test('grupo com um item só aparece direto no menu, sem tela de dentro', async () => {
  const { container } = await render(guest.id);
  expect(byLabel(container, m.chat_menu_team())).toBeNull();
  expect(byLabel(container, m.par_titulo())).not.toBeNull();
});

test('a tela de dentro volta ao menu pelo mesmo botão, sem fechar', async () => {
  const { container, onClose } = await render(own.id, false, 'conversation', 'claude');
  await act(async () => { byLabel(container, m.chat_menu_session())!.click(); });
  expect(byLabel(container, m.arq_aba())).toBeNull();
  expect(byLabel(container, m.bastao_menu())).not.toBeNull();
  await act(async () => { byLabel(container, m.comum_voltar())!.click(); });
  expect(byLabel(container, m.arq_aba())).not.toBeNull();
  expect(onClose).not.toHaveBeenCalled();
});
