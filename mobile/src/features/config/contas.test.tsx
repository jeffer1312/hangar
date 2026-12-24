// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import type { AccessibilityActionEvent } from 'react-native';
import { createRoot } from 'react-dom/client';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const calls = vi.hoisted(() => ({
  list: vi.fn(),
  credentials: vi.fn(),
  engines: vi.fn(),
  agy: vi.fn(),
  login: null as { server: unknown; accountId?: string } | null,
  agyLogin: null as { server: unknown; accountId?: string } | null,
  agyLoginDone: null as null | ((accountId: string) => void),
  terms: null as null | { onDone: () => void; onSignIn: () => void; onOpenTerminal: () => void; onClose: () => void },
  createSession: vi.fn(),
  abandonAgy: vi.fn(),
  saveOrder: vi.fn(),
}));

const server = { id: 'server-b', label: 'Servidor B', baseUrl: 'https://b.local', token: 'token-b' };

vi.mock('../../stores/servers', () => ({
  useServers: (selector: (state: { active: () => typeof server; servers: typeof server[]; activeId: string }) => unknown) =>
    selector({ active: () => server, servers: [server], activeId: server.id }),
}));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getCodexAccountsForServer: calls.list,
  getCredentialsForServer: calls.credentials,
  getEnginesForServer: calls.engines,
  getAntigravityAccountsForServer: calls.agy,
  getOpenCodeProviders: async () => ({ installed: false, running: false, providers: [] }),
  createSessionForServer: calls.createSession,
  saveAccountOrderForServer: calls.saveOrder,
}));
const stored = vi.hoisted(() => new Map<string, string>());
vi.mock('../../stores/prefs', () => ({ prefs: {
  getString: (key: string) => stored.get(key), set: (key: string, value: string) => { stored.set(key, value); }, remove: (key: string) => { stored.delete(key); },
} }));
vi.mock('expo-linking', () => ({ openURL: vi.fn() }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: vi.fn(), replace: vi.fn() }) }));
// O menu nativo não carrega no teste: as opções viram botões.
vi.mock('@react-native-menu/menu', () => ({ MenuView: ({ actions, onPressAction, children }: {
  actions: { id: string; title: string; attributes?: { disabled?: boolean } }[]; onPressAction: (event: { nativeEvent: { event: string } }) => void; children: ReactNode }) =>
  createElement('div', null, children, ...actions.map((a) => createElement('button', { key: a.id, 'aria-label': a.title, disabled: a.attributes?.disabled,
    onClick: () => onPressAction({ nativeEvent: { event: a.id } }) }))) }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
// A folha da etiqueta puxa o teclado e a área segura nativos, que não carregam no teste.
vi.mock('../machines/parts', () => ({ MachineSheet: () => null, Notice: () => null }));
vi.mock('../../ui/Sheet', () => ({
  Sheet: ({ children, open }: { children: ReactNode; open?: boolean }) => open === false ? null : createElement('div', null, children),
}));
vi.mock('./CodexContaLogin', () => ({
  forgetCodexLogin: vi.fn(),
  CodexContaLogin: (props: { server: unknown; accountId?: string; onComplete: () => void }) => {
    calls.login = { server: props.server, accountId: props.accountId };
    return createElement('div', { 'data-testid': 'codex-login' }, props.accountId ?? 'new');
  },
}));
vi.mock('./AntigravityContaLogin', () => ({
  abandonAntigravityLogin: calls.abandonAgy,
  AntigravityContaLogin: (props: { server: unknown; accountId?: string; onComplete: (accountId: string) => void }) => {
    calls.agyLogin = { server: props.server, accountId: props.accountId };
    calls.agyLoginDone = props.onComplete;
    return createElement('div', { 'data-testid': 'agy-login' }, props.accountId ?? 'new');
  },
}));
vi.mock('./AntigravityTermos', () => ({
  AntigravityTermos: (props: NonNullable<typeof calls.terms>) => {
    calls.terms = props;
    return createElement('div', { 'data-testid': 'agy-terms' });
  },
}));
vi.mock('./Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('./SettingsRow', () => ({
  SettingsRow: ({ title, description, children }: { title: string; description?: string; children?: ReactNode }) =>
    createElement('section', null, createElement('strong', null, title), description ? createElement('span', null, description) : null, children),
}));
vi.mock('./SectionCard', () => ({
  SectionCard: ({ title, subtitle, extra, children }: { title?: string; subtitle?: string; extra?: ReactNode; children?: ReactNode }) =>
    createElement('article', null, title, subtitle ? createElement('small', null, subtitle) : null, extra, children),
}));
vi.mock('./InfoNotice', () => ({ InfoNotice: ({ text }: { text: string }) => createElement('p', null, text) }));
vi.mock('./PageHeader', () => {
  const Pill = ({ label, onPress }: { label: string; onPress: () => void }) => createElement('button', { onClick: onPress }, label);
  return {
    Pill,
    PageHeader: ({ title, actions }: { title: string; actions?: Array<{ label: string; onPress: () => void }> }) =>
      createElement('header', null, title, ...(actions ?? []).map((a) => createElement(Pill, { key: a.label, ...a }))),
  };
});
vi.mock('@hangar/core/src/paraglide/messages', async original => ({
  ...await original<typeof import('@hangar/core/src/paraglide/messages')>(),
  contas_descricao: () => 'credenciais',
  contas_secao_claude_leg: () => 'leg assinaturas',
  contas_secao_modelos_leg: () => 'leg modelos',
  contas_secao_outros_leg: () => 'leg outras',
  contas_atualizar: () => 'Atualizar',
  contas_nova: () => '+ Nova conta',
  contas_entrar: () => 'Entrar',
  lista_remover: () => 'Remover',
  comum_apagar: () => 'Apagar',
  comum_cancelar: () => 'Cancelar',
  codex_account_delete_failed: () => 'Não foi possível apagar a conta Codex.',
  contas_tipo_chave: () => 'Chave de API',
  contas_secao_claude: () => 'Assinaturas',
  contas_secao_modelos: () => 'Modelos',
  contas_secao_outros: () => 'Outras chaves',
  comum_carregando: () => 'Carregando…',
  maquinas_titulo: () => 'Máquinas',
  maquinas_vazio: () => 'Nenhuma máquina',
  contas_email_plano: ({ email, max }: { email: string; max: string }) => `${email} · ${max}`,
  contas_nao_conectada: () => 'Não está conectada',
  codex_ui_unknown: () => 'Autenticação indisponível',
  codex_ui_account: () => 'Conta do Codex',
  novacred_codex_nome: () => 'Conta do ChatGPT (Codex)',
  login_fechar: () => 'Fechar',
  erro_desconhecido: () => 'Erro',
}));

import { motivoLoginIndisponivel, type Credencial } from '@hangar/core';
import Contas from '../../../app/config/contas';
import { AccountOrderMenu, type AccountOrderPress } from '../accounts/AccountOrder';
import { keptGet, keptKey, keptSet, serverScope } from './keptState';
import * as m from '@hangar/core/src/paraglide/messages';

describe('contas Codex', () => {
  beforeEach(() => {
    calls.list.mockReset();
    calls.credentials.mockReset();
    calls.engines.mockReset();
    calls.engines.mockResolvedValue({ motores: {}, arquivo_corrompido: false, arquivo_caminho: '' });
    calls.agy.mockReset();
    calls.agy.mockResolvedValue({ instalado: false, contas: [] });
    calls.login = null;
    calls.agyLogin = null;
    calls.agyLoginDone = null;
    calls.terms = null;
    calls.createSession.mockReset();
    calls.abandonAgy.mockReset();
    calls.saveOrder.mockReset();
    calls.list.mockResolvedValue([
      { id: 'default', credential_id: 'codex:/default', name: 'Padrão', home: '/default', is_default: true, auth: { method: 'oauth', status: 'connected', email: 'a@example.com', plan: 'Plus' }, sync: { status: 'ready', trust_pending: false, issues: [] } },
      { id: 'work', credential_id: 'codex:/work', name: 'Trabalho', home: '/work', is_default: false, auth: { method: 'oauth', status: 'disconnected', email: null, plan: null }, sync: { status: 'ready', trust_pending: false, issues: [] } },
    ]);
    calls.credentials.mockResolvedValue([
      { id: 'claude:/main', tipo: 'claude', auth_method: 'oauth', nome: 'Claude', nome_natural: 'Claude', ativa: true, usos: [], login: { estado: 'ok', loggedIn: true, email: 'claude@example.com', plano: 'Max' } },
      { id: 'codex:/work', tipo: 'codex', auth_method: 'oauth', codex_account: 'work', nome: 'Codex OAuth', nome_natural: 'Codex OAuth', ativa: true, usos: [] },
      { id: 'key:other', tipo: 'chave', auth_method: 'api_key', nome: 'API key', nome_natural: 'API key', ativa: true, usos: [] },
      { id: 'unknown', tipo: 'chave', auth_method: 'unknown', nome: 'Unknown', nome_natural: 'Unknown', ativa: true, usos: [] },
    ]);
  });

  it('lê e autentica no servidor ativo, mantendo a conta escolhida', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());

    expect(calls.list).toHaveBeenCalledWith(server, expect.any(AbortSignal));
    expect(calls.credentials).toHaveBeenCalledWith(server, false, expect.any(AbortSignal));
    expect(container.textContent).toContain('Servidor B');
    expect((container.textContent?.match(/Trabalho/g) ?? []).length).toBe(1);
    expect(container.textContent).not.toContain('Codex OAuth');
    // Lista única: os títulos de seção saíram.
    expect(container.textContent).not.toContain('Assinaturas');
    expect(container.textContent).not.toContain('Outras chaves');
    expect(container.textContent).toContain('Claude');
    expect(container.textContent).toContain('API key');
    expect(container.textContent).toContain('Unknown');
    expect((container.textContent?.match(/API key/g) ?? []).length).toBe(1);
    expect((container.textContent?.match(/Unknown/g) ?? []).length).toBe(1);
    const work = [...container.querySelectorAll('button')].find((button) => button.textContent === 'Entrar');
    expect(work).toBeTruthy();
    await act(async () => work!.click());
    expect(calls.login).toEqual({ server, accountId: 'work' });

    const novo = [...container.querySelectorAll('button')].find((button) => button.textContent === '+ Nova conta');
    await act(async () => novo!.click());
    expect(calls.login).toEqual({ server, accountId: undefined });
    root.unmount();
  });

  it.each([
    ['o Codex', () => calls.list.mockRejectedValue(new Error('codex-fora')), ['Claude', 'API key'], ['Trabalho'], m.mobile_accounts_codex_error, 'codex-fora'],
    ['as credenciais', () => calls.credentials.mockRejectedValue(new Error('credenciais-fora')), ['Trabalho'], ['API key'], m.mobile_accounts_credentials_error, 'credenciais-fora'],
  ] as const)('falha só ao ler %s: as outras contas aparecem e o aviso diz qual leitura falhou', async (_name, fail, shown, hidden, notice, cause) => {
    fail();
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());

    for (const text of shown) expect(container.textContent).toContain(text);
    for (const text of hidden) expect(container.textContent).not.toContain(text);
    const alerts = [...container.querySelectorAll('[role="alert"]')].map((node) => node.textContent ?? '');
    expect(alerts).toHaveLength(1);
    expect(alerts[0]).toContain(notice());
    expect(alerts[0]).toContain(cause);
    expect(container.textContent).not.toContain('Carregando…');
    root.unmount();
  });

  it('sair e voltar: o login do Codex aberto volta aberto na mesma conta', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    const work = [...container.querySelectorAll('button')].find((button) => button.textContent === 'Entrar');
    await act(async () => work!.click());
    expect(container.querySelector('[data-testid="codex-login"]')?.textContent).toBe('work');
    await act(async () => root.unmount());

    calls.login = null;
    const back = document.createElement('div');
    const again = createRoot(back);
    await act(async () => again.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    expect(back.querySelector('[data-testid="codex-login"]')?.textContent).toBe('work');
    expect(calls.login).toEqual({ server, accountId: 'work' });
    await act(async () => again.unmount());
  });

  it('motor com uma conta do proxy de fora diz qual e por quê', async () => {
    calls.credentials.mockResolvedValue([{ id: 'chave:gpt', tipo: 'chave', auth_method: 'api_key', nome: 'GPT', nome_natural: 'GPT', ativa: false, usos: ['claude_code'] }]);
    calls.engines.mockResolvedValue({ arquivo_corrompido: false, arquivo_caminho: '',
      motores: { gpt: { label: 'GPT', base_url: 'http://127.0.0.1:8317', model: 'gpt-6.1-sol', cliproxy_accounts: [], cliproxy_warning: 'ruim.json: JSON inválido' } } });
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    expect(container.textContent).toContain('ruim.json: JSON inválido');
    await act(async () => root.unmount());
  });

  it('o editor guardado de um motor apagado em outro lugar fecha ao reler a lista, sem recriá-lo em branco', async () => {
    const editing = keptKey('engines', serverScope(server), 'editing');
    keptSet(editing, 'apagado');
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    expect(keptGet(editing, 'aberto')).toBeNull();
    await act(async () => root.unmount());
  });

  it('diz por que o login não foi conferido no lugar do indisponível genérico', async () => {
    const claude = { id: 'claude:/main', tipo: 'claude', auth_method: 'oauth', nome: 'Claude', nome_natural: 'Claude', ativa: true, usos: [],
      login: { estado: 'indisponivel', loggedIn: null, email: null, plano: null, motivo: 'cli-indisponivel' } } as Credencial;
    const codexConta = { id: 'codex:/work', tipo: 'codex', auth_method: 'oauth', codex_account: 'work', nome: 'Codex OAuth', nome_natural: 'Codex OAuth', ativa: false, usos: [],
      login: { estado: 'indisponivel', loggedIn: null, email: null, plano: null, motivo: 'prazo' } } as Credencial;
    const codexSolta = { id: 'codex:/solta', tipo: 'codex', auth_method: 'unknown', codex_account: 'solta', nome: 'Solta', nome_natural: 'Solta', ativa: false, usos: [],
      login: { estado: 'indisponivel', loggedIn: null, email: null, plano: null, motivo: 'leitura-falhou' } } as Credencial;
    calls.list.mockResolvedValue([
      { id: 'work', credential_id: 'codex:/work', name: 'Trabalho', home: '/work', is_default: true, auth: { method: 'oauth', status: 'unavailable', email: null, plan: null }, sync: { status: 'ready', trust_pending: false, issues: [] } },
    ]);
    calls.credentials.mockResolvedValue([claude, codexConta, codexSolta]);
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());

    // Título, email e descrição ficam no mesmo bloco de textos; a descrição é o último.
    const description = (title: string) => [...container.querySelectorAll('span')]
      .find((node) => node.textContent === title && !node.closest('[role="radiogroup"]'))?.parentElement?.parentElement?.lastElementChild?.textContent;
    for (const row of [claude, codexConta, codexSolta]) expect(motivoLoginIndisponivel(row)).toBeTruthy();
    expect(description('Claude')).toContain(motivoLoginIndisponivel(claude));
    expect(description('Trabalho')).toBe(motivoLoginIndisponivel(codexConta));
    expect(description('Solta')).toBe(motivoLoginIndisponivel(codexSolta));
    root.unmount();
  });

  it('o menu da conta grava a ordem do agente dela e o número aparece; a falha fica na tela', async () => {
    const claude = (id: string, nome: string) => ({ id, tipo: 'claude', auth_method: 'oauth', nome, nome_natural: nome, ativa: false, usos: [],
      login: { estado: 'ok', loggedIn: true, email: null, plano: 'max' } });
    calls.credentials.mockResolvedValue([claude('claude:/a', 'Bravo'), claude('claude:/b', 'Alfa')]);
    calls.list.mockResolvedValue([]);
    calls.saveOrder.mockResolvedValueOnce(['claude:/b']).mockRejectedValueOnce(new Error('sem resposta'));
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    const first = () => [...container.querySelectorAll('button')].filter((b) => b.getAttribute('aria-label') === m.native_usage_card_order_first());
    expect(first()).toHaveLength(2);
    await act(async () => first()[1].click());
    expect(calls.saveOrder).toHaveBeenLastCalledWith(server, 'claude', ['claude:/b']);
    expect(container.querySelector(`[aria-label="${m.mobile_account_order_place({ n: 1 })}"]`)?.textContent).toBe('1');
    await act(async () => first()[0].click());
    expect(calls.saveOrder).toHaveBeenLastCalledWith(server, 'claude', ['claude:/a', 'claude:/b']);
    expect(container.textContent).toContain(m.native_usage_card_order_failed({ reason: 'sem resposta' }));
    calls.saveOrder.mockClear();
    calls.saveOrder.mockReturnValueOnce(new Promise(() => {}));
    await act(async () => first()[0].click());
    await act(async () => first()[0].click());
    expect(calls.saveOrder).toHaveBeenCalledTimes(1);
    expect(container.textContent).toContain(m.native_usage_card_order_failed({ reason: m.mobile_account_order_saving() }));
    root.unmount();
  });
  it('a leitura pedida antes de gravar a ordem não desfaz o número da conta', async () => {
    const claude = (id: string, nome: string) => ({ id, tipo: 'claude', auth_method: 'oauth', nome, nome_natural: nome, ativa: false, usos: [],
      login: { estado: 'ok', loggedIn: true, email: null, plano: 'max' } });
    const before = [claude('claude:/a', 'Bravo'), claude('claude:/b', 'Alfa')];
    let answer: (rows: unknown) => void = () => {};
    calls.credentials.mockResolvedValueOnce(before).mockReturnValueOnce(new Promise((resolve) => { answer = resolve; }));
    calls.list.mockResolvedValue([]);
    calls.saveOrder.mockResolvedValueOnce(['claude:/b']);
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    const buttons = () => [...container.querySelectorAll('button')];
    await act(async () => buttons().find((b) => b.textContent === 'Atualizar')!.click());
    await act(async () => buttons().filter((b) => b.getAttribute('aria-label') === m.native_usage_card_order_first())[1].click());
    await act(async () => answer(before));
    expect(calls.credentials).toHaveBeenCalledTimes(2);
    expect(container.querySelector(`[aria-label="${m.mobile_account_order_place({ n: 1 })}"]`)?.textContent).toBe('1');
    root.unmount();
  });
  it('o leitor de tela recebe só as opções que mudam a ordem, e a escolhida grava', async () => {
    const save = vi.fn();
    let press: AccountOrderPress = {};
    const root = createRoot(document.createElement('div'));
    await act(async () => root.render(createElement(AccountOrderMenu, { order: ['claude:/a', 'claude:/b'], id: 'claude:/b', title: 'Alfa', onSave: save,
      children: (given: AccountOrderPress) => { press = given; return createElement('div'); } })));
    expect(press.accessibilityActions?.map((action) => action.name)).toEqual(['first', 'up', 'remove']);
    press.onAccessibilityAction?.({ nativeEvent: { actionName: 'remove' } } as AccessibilityActionEvent);
    expect(save).toHaveBeenCalledWith(['claude:/a']);
    root.unmount();
  });
  it('filtra por agente, busca por email e guarda a ordem escolhida', async () => {
    stored.clear();
    calls.credentials.mockResolvedValue([
      { id: 'claude:/a', tipo: 'claude', auth_method: 'oauth', nome: 'Bravo', nome_natural: 'Bravo', ativa: false, usos: [],
        login: { estado: 'ok', loggedIn: true, email: 'bravo@example.com', plano: 'max' },
        cota: { estado: 'lida', janelas: [{ rotulo: '5h', pct: 10 }] } },
      { id: 'claude:/b', tipo: 'claude', auth_method: 'oauth', nome: 'Alfa', nome_natural: 'Alfa', ativa: true, usos: [],
        login: { estado: 'ok', loggedIn: true, email: 'alfa@example.com', plano: 'pro' },
        cota: { estado: 'lida', janelas: [{ rotulo: '5h', pct: 90 }] } },
    ]);
    calls.list.mockResolvedValue([]);
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    const names = () => [...container.querySelectorAll('span')].map((s) => s.textContent).filter((t) => t === 'Alfa' || t === 'Bravo');
    const press = async (label: string) => {
      const target = [...container.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === label);
      expect(target, label).toBeTruthy();
      await act(async () => target!.click());
    };

    // Sem ordem escolhida, a que está em uso vem primeiro.
    expect(names()).toEqual(['Alfa', 'Bravo']);
    await press(`${m.accounts_list_filter_codex()} 0`);
    expect(names()).toEqual([]);
    expect(container.textContent).toContain(m.accounts_list_empty());
    await press(`${m.accounts_list_filter_all()} 2`);

    const nameAsc = m.accounts_list_sort_state({ column: m.accounts_list_sort_name(), direction: m.accounts_list_sort_asc() });
    await press(`${m.accounts_list_sort()}: ${m.accounts_list_sort_default()}`);
    await press(m.accounts_list_sort_name());
    expect(names()).toEqual(['Alfa', 'Bravo']);
    expect(JSON.parse(stored.get('accounts_sort')!)).toEqual({ key: 'name', dir: 1 });
    await press(`${m.accounts_list_sort()}: ${nameAsc}`);
    await press(nameAsc);
    expect(names()).toEqual(['Bravo', 'Alfa']);
    expect(JSON.parse(stored.get('accounts_sort')!)).toEqual({ key: 'name', dir: -1 });
    root.unmount();

    // A ordem volta ao abrir a tela de novo.
    const again = document.createElement('div');
    const root2 = createRoot(again);
    await act(async () => root2.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    expect([...again.querySelectorAll('span')].map((s) => s.textContent).filter((t) => t === 'Alfa' || t === 'Bravo')).toEqual(['Bravo', 'Alfa']);
    root2.unmount();
  });
  it('lista as contas Google pelo estado do agy, entra na padrão e apaga a adicional; Termos só na padrão', async () => {
    calls.list.mockResolvedValue([]);
    calls.credentials.mockResolvedValue([
      { id: 'antigravity:/h/.gemini', tipo: 'antigravity', auth_method: 'oauth', nome: 'Google (padrão)', nome_natural: 'Google (padrão)',
        ativa: false, usos: [], login: { estado: 'ok', loggedIn: false } },
      { id: 'antigravity:/h/.antigravity-trabalho', tipo: 'antigravity', auth_method: 'oauth', nome: 'trabalho', nome_natural: 'trabalho',
        ativa: false, usos: [], login: { estado: 'ok', loggedIn: true } },
    ]);
    calls.agy.mockResolvedValue({ instalado: true, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: false, termos_aceitos: false, em_uso: false },
      { id: 'trabalho', padrao: false, pasta: '/h/.antigravity-trabalho', credencial: 'antigravity:/h/.antigravity-trabalho',
        logado: true, email: 'trabalho@example.com', termos_aceitos: true, em_uso: false },
    ] });
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    await act(async () => Promise.resolve());

    expect(calls.agy).toHaveBeenCalledWith(server);
    expect(container.textContent).toContain(m.mobile_antigravity_default_account());
    expect(container.textContent).toContain('trabalho');
    // O e-mail com que o agy entrou aparece na linha da conta.
    expect(container.textContent).toContain('trabalho@example.com');
    expect(container.textContent).toContain(m.mobile_antigravity_terms_pending());
    expect(container.textContent).toContain(m.mobile_antigravity_no_quota());
    // Termos pendentes na padrão: a ação existe, e o texto diz que quem aceita é a pessoa.
    expect(container.textContent).toContain(m.mobile_antigravity_accept_terms());
    expect(container.textContent).toContain(m.mobile_antigravity_accept_terms_hint());
    const buttons = () => [...container.querySelectorAll('button')];
    // A padrão fora entra; a adicional logada sai e pode ser apagada, sem o botão dos Termos.
    expect(buttons().filter((b) => b.textContent === 'Entrar')).toHaveLength(1);
    expect(buttons().filter((b) => b.textContent === m.contas_sair())).toHaveLength(1);
    expect(buttons().filter((b) => b.textContent === m.lista_remover())).toHaveLength(1);
    expect(buttons().filter((b) => b.textContent === m.mobile_antigravity_accept_terms())).toHaveLength(1);
    // O atalho abre a folha que escolhe entre a padrão e uma adicional nova.
    expect(buttons().some((b) => b.textContent === m.mobile_accounts_antigravity_add())).toBe(true);
    await act(async () => buttons().find((b) => b.textContent === 'Entrar')!.click());
    expect(calls.agyLogin).toEqual({ server, accountId: 'default' });
    expect(calls.abandonAgy).not.toHaveBeenCalled();
    // Outra folha no lugar: a tentativa da padrão não fica sem dono.
    await act(async () => buttons().find((b) => b.textContent === m.mobile_accounts_antigravity_add())!.click());
    expect(calls.agyLogin).toEqual({ server, accountId: undefined });
    expect(calls.abandonAgy).toHaveBeenCalledExactlyOnceWith(server, 'default');
    root.unmount();
  });

  it('Aceitar os Termos abre o painel; Entrar leva ao login, e o login concluído com Termos pendentes volta ao painel', async () => {
    const pending = { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: true, termos_aceitos: false, em_uso: false };
    calls.list.mockResolvedValue([]);
    calls.credentials.mockResolvedValue([
      { id: 'antigravity:/h/.gemini', tipo: 'antigravity', auth_method: 'oauth', nome: 'Google (padrão)', nome_natural: 'Google (padrão)',
        ativa: false, usos: [], login: { estado: 'ok', loggedIn: true } },
    ]);
    calls.agy.mockResolvedValue({ instalado: true, contas: [pending] });
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    await act(async () => Promise.resolve());
    const terms = () => container.querySelector('[data-testid="agy-terms"]');
    const login = () => container.querySelector('[data-testid="agy-login"]');

    expect(terms()).toBeNull();
    await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent === m.mobile_antigravity_accept_terms())!.click());
    expect(terms()).toBeTruthy();
    expect(calls.createSession).not.toHaveBeenCalled();

    await act(async () => calls.terms!.onSignIn());
    expect(terms()).toBeNull();
    expect(calls.agyLogin).toEqual({ server, accountId: 'default' });

    await act(async () => calls.agyLoginDone!('default'));
    await act(async () => Promise.resolve());
    await act(async () => Promise.resolve());
    expect(login()).toBeNull();
    expect(terms()).toBeTruthy();
    // A página fechou a folha sozinha: o "Concluído" guardado nela não volta no próximo Entrar.
    expect(calls.abandonAgy).toHaveBeenCalledExactlyOnceWith(server, 'default');
    root.unmount();
  });

  it('login concluído com os Termos já aceitos não abre o painel', async () => {
    calls.list.mockResolvedValue([]);
    calls.credentials.mockResolvedValue([]);
    calls.agy.mockResolvedValue({ instalado: true, contas: [] });
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    await act(async () => Promise.resolve());
    await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent === m.mobile_accounts_antigravity_add())!.click());
    calls.agy.mockResolvedValue({ instalado: true, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: true, termos_aceitos: true, em_uso: false },
    ] });
    await act(async () => calls.agyLoginDone!('default'));
    await act(async () => Promise.resolve());
    await act(async () => Promise.resolve());
    expect(container.querySelector('[data-testid="agy-terms"]')).toBeNull();
    root.unmount();
  });

  it('Abrir no terminal, depois de o painel falhar, abre a sessão agy-termos na casa da máquina', async () => {
    calls.list.mockResolvedValue([]);
    calls.credentials.mockResolvedValue([]);
    calls.agy.mockResolvedValue({ instalado: true, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: true, termos_aceitos: false, em_uso: false },
    ] });
    calls.createSession.mockResolvedValue({ name: 'agy-termos' });
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    await act(async () => Promise.resolve());
    await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent === m.mobile_antigravity_accept_terms())!.click());
    await act(async () => calls.terms!.onOpenTerminal());
    expect(calls.createSession).toHaveBeenCalledWith(server, { name: 'agy-termos', cwd: '/h', provider: 'antigravity', headless: false });
    expect(container.querySelector('[data-testid="agy-terms"]')).toBeNull();
    root.unmount();
  });

  it('com o agy instalado e a padrão ainda sem pasta, o atalho abre o login da padrão', async () => {
    calls.list.mockResolvedValue([]);
    calls.credentials.mockResolvedValue([]);
    calls.agy.mockResolvedValue({ instalado: true, contas: [] });
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    await act(async () => Promise.resolve());

    await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent === m.mobile_accounts_antigravity_add())!.click());
    expect(calls.agyLogin).toEqual({ server, accountId: undefined });
    root.unmount();
  });

  it('sem o agy instalado não oferece entrar nem conta nova', async () => {
    calls.list.mockResolvedValue([]);
    calls.credentials.mockResolvedValue([]);
    calls.agy.mockResolvedValue({ instalado: false, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: null, termos_aceitos: true, em_uso: false },
    ] });
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Contas)));
    await act(async () => Promise.resolve());
    await act(async () => Promise.resolve());

    expect(container.textContent).toContain(m.erro_agy_ausente());
    expect([...container.querySelectorAll('button')].some((b) => b.textContent === 'Entrar')).toBe(false);
    expect([...container.querySelectorAll('button')].some((b) => b.textContent === m.mobile_accounts_antigravity_add())).toBe(false);
    root.unmount();
  });
});
