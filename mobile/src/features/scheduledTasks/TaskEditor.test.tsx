// @vitest-environment happy-dom
import './TaskEditor.nativeSetup';
import { act, createElement, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vitest';
import { ciFailedTrigger, configureApi, otherTrigger, updateScheduledTask, _limparEsfriamentoParaTestes, type ScheduledTask, type ScheduledTaskInput } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';
import { useServers } from '../../stores/servers';
import { _resetDiagForTests } from '../../../../packages/core/src/diag';
import { TaskEditor } from './TaskEditor';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const server = { id: 's', label: 'server', baseUrl: 'https://example.test', token: 'owner' };
const other = { id: 'o', label: 'outra-maquina', baseUrl: 'https://other.test', token: 'owner' };
const task: ScheduledTask = { id: 't', revision: 3, name: 'nome-original', prompt: 'pedido-original', enabled: true,
  schedule: { kind: 'weekly', weekdays: [1, 2], time: '09:00' }, target: { kind: 'session', name: 'destino', session_key: 'vida-original' },
  next_run_at: null, last_run_at: null, last_status: 'never', last_error: null, last_session: null };
let root: Root;
let host: HTMLDivElement;
let fetchMock: MockInstance<typeof globalThis.fetch>;
let writes: ScheduledTaskInput[];
let write: (input: ScheduledTaskInput) => Promise<Response>;
let providers: Record<string, { disponivel: boolean; default?: boolean; task_default?: boolean }>;
const originalServers = useServers.getState();
const close = vi.fn();
const reload = vi.fn();
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });

beforeEach(() => {
  _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); _resetDiagForTests();
  useServers.setState({ servers: [server], activeId: server.id });
  configureApi({ getBaseUrl: () => server.baseUrl, getToken: () => server.token, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  close.mockReset(); reload.mockReset(); writes = [];
  providers = { codex: { default: true, disponivel: true }, claude: { disponivel: true, task_default: true } };
  write = async (input) => json({ ...task, ...input, revision: 4 });
  fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, init) => {
    const path = new URL(String(url)).pathname;
    expect(new Headers(init?.headers).get('Authorization')).toBe('Bearer owner');
    if (path === '/api/sessions') return json(new URL(String(url)).host === 'other.test' ? [{ name: 'remota', state: 'idle' }] : [{ name: 'destino', state: 'idle' }]);
    if (path === '/api/providers') return json(providers);
    if (path === '/api/model-options') return json({ models: [{ id: 'model-default', name: 'modelo-catalogo' }], default: 'model-default' });
    if (path === '/api/session-defaults') return json({ defaults: null });
    if (path === '/api/codex-contas') return json([]);
    if (path === '/api/claude-configs') return json([]);
    if (path === '/api/scheduled-tasks/t' && init?.method === 'PUT') { const input = JSON.parse(String(init.body)); writes.push(input); return write(input); }
    throw new Error(`Rota inesperada: ${String(url)}`);
  });
  host = document.createElement('div'); root = createRoot(host);
});
afterEach(async () => { await act(async () => root.unmount()); vi.useRealTimers(); vi.restoreAllMocks(); _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); _resetDiagForTests(); useServers.setState(originalServers, true); });
const mount = async (editing = task, clockOffset = 0) => act(async () => root.render(createElement(TaskEditor, { server, timezone: 'America/Sao_Paulo', task: editing, clockOffset,
  onSave: (input) => updateScheduledTask(server, editing.id, editing.revision, input).then(() => undefined), onReload: reload, onClose: close })));
const save = () => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent === m.scheduled_save())!;

it('mantém o pedido e a identidade do destino após erro de rede e permite tentar de novo', async () => {
  write = async (input) => { if (writes.length === 1) throw new Error('rede indisponível'); return json({ ...task, ...input, revision: 4 }); };
  await mount();
  await act(async () => save().click());
  expect(host.textContent).toContain('rede indisponível');
  expect(close).not.toHaveBeenCalled();
  expect(host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.scheduled_name()}"]`)?.value).toBe('nome-original');
  await act(async () => save().click());
  expect(writes).toHaveLength(2);
  expect(writes[1]).toMatchObject({ name: 'nome-original', prompt: 'pedido-original', revision: 3, target: { name: 'destino', session_key: 'vida-original' } });
  expect(fetchMock.mock.calls.map(([url]) => new URL(String(url)).pathname)).toContain('/api/sessions');
});

it('bloqueia cliques duplicados e mostra a revisão concorrente sem apagar o rascunho', async () => {
  let finish!: (response: Response) => void;
  write = () => new Promise((resolve) => { finish = resolve; });
  await mount();
  await act(async () => { save().click(); save().click(); });
  expect(writes).toHaveLength(1);
  await act(async () => finish(json({ detail: { code: 'scheduled_revision_conflict', msg: 'changed' } }, 409)));
  expect(host.textContent).toContain(m.scheduled_revision_conflict());
  expect(save().disabled).toBe(true);
  expect(host.textContent).toContain(m.scheduled_reload_draft());
  expect(close).not.toHaveBeenCalled();
  expect(writes[0]).toMatchObject({ name: 'nome-original', prompt: 'pedido-original', target: { session_key: 'vida-original' } });
});

it('sem escolha mostra e grava o Claude, mesmo com outro agente como último usado', async () => {
  await mount({ ...task, target: { kind: 'new', launch: { cwd: '/projeto' }, worktree: false } });
  expect(host.textContent).toContain('Claude');
  await act(async () => save().click());
  const urls = fetchMock.mock.calls.map(([url]) => String(url));
  expect(urls).toContain('https://example.test/api/model-options?provider=claude');
  expect(urls).toContain('https://example.test/api/session-defaults?provider=claude');
  expect(urls).toContain('https://example.test/api/claude-configs');
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({ target: { kind: 'new', launch: { cwd: '/projeto', provider: 'claude' }, worktree: false } });
});

it('com o Claude deslogado mostra e grava o agente que o servidor indica para tarefas', async () => {
  providers = { claude: { disponivel: true }, opencode: { disponivel: true, default: true }, codex: { disponivel: true, task_default: true } };
  await mount({ ...task, target: { kind: 'new', launch: { cwd: '/projeto' }, worktree: false } });
  expect(host.textContent).toContain('Codex');
  await act(async () => save().click());
  expect(writes[0]).toMatchObject({ target: { kind: 'new', launch: { cwd: '/projeto', provider: 'codex' } } });
});

it('sem agente de assinatura no servidor, pede a escolha em vez de gravar o Claude', async () => {
  providers = { claude: { disponivel: true, task_default: false }, opencode: { disponivel: true, default: true, task_default: false } };
  await mount({ ...task, target: { kind: 'new', launch: { cwd: '/projeto' }, worktree: false } });
  expect(host.textContent).toContain(m.scheduled_agent_choose());
  await act(async () => save().click());
  expect((writes[0].target as { launch: object }).launch).toEqual({ cwd: '/projeto' });
});

it('com servidor antigo e o Claude ausente, não grava o Claude', async () => {
  providers = { claude: { disponivel: false }, codex: { disponivel: true, default: true } };
  await mount({ ...task, target: { kind: 'new', launch: { cwd: '/projeto' }, worktree: false } });
  expect(host.textContent).toContain(m.scheduled_agent_choose());
  await act(async () => save().click());
  expect((writes[0].target as { launch: object }).launch).toEqual({ cwd: '/projeto' });
});

it('grava o provedor quando a pessoa o escolhe', async () => {
  await mount({ ...task, target: { kind: 'new', launch: { cwd: '/projeto' }, worktree: false } });
  const row = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith(`${m.scheduled_agent()}:`))!;
  await act(async () => row.click());
  const codex = [...host.querySelectorAll<HTMLElement>('button, [role="button"], [role="menuitem"]')].find((b) => b.getAttribute('aria-label') === 'Codex' || b.textContent === 'Codex')!;
  await act(async () => codex.click());
  for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
  expect(host.textContent).toContain('Codex');
  await act(async () => save().click());
  expect(writes[0]).toMatchObject({ target: { kind: 'new', launch: { cwd: '/projeto', provider: 'codex' } } });
});

it('editar devolve o nome da conversa e o campo que junta os avisos, que a tela não mostra', async () => {
  const target = { kind: 'new' as const, launch: { cwd: '/projeto' }, worktree: false, session_name: 'video-{{body.id}}' };
  await mount({ ...task, schedule: { kind: 'webhook', ...otherTrigger(), continue_by: 'body.id' }, target });
  await act(async () => save().click());
  expect(writes[0]).toMatchObject({ schedule: { kind: 'webhook', continue_by: 'body.id' }, target: { session_name: 'video-{{body.id}}' } });
});

it('editar não manda a etapa e o título do cartão: sem o campo, o servidor os conserva', async () => {
  await mount({ ...task, card: { step: '{{body.step}}', title: '{{body.title}}' } });
  await act(async () => save().click());
  expect(writes).toHaveLength(1);
  expect(writes[0]).not.toHaveProperty('card');
});

it('escolher de novo o aviso do CI conserva o campo que junta os avisos', async () => {
  const target = { kind: 'new' as const, launch: { cwd: '/projeto' }, worktree: false };
  await mount({ ...task, schedule: { kind: 'webhook', ...ciFailedTrigger(), continue_by: 'body.id' }, target });
  await pick(m.scheduled_webhook_notice(), m.scheduled_webhook_ci());
  await act(async () => save().click());
  expect(writes[0]).toMatchObject({ schedule: { kind: 'webhook', ...ciFailedTrigger(), continue_by: 'body.id' } });
});

it('trocar o destino para uma sessão tira o campo que junta os avisos', async () => {
  const target = { kind: 'new' as const, launch: { cwd: '/projeto' }, worktree: false };
  await mount({ ...task, schedule: { kind: 'webhook', ...otherTrigger(), continue_by: 'body.id' }, target });
  await pick(m.scheduled_where(), m.scheduled_target_session());
  await pick(m.scheduled_session(), 'destino');
  await act(async () => save().click());
  expect(writes[0]).toMatchObject({ schedule: { kind: 'webhook' }, target: { kind: 'session', name: 'destino' } });
  expect(writes[0].schedule).not.toHaveProperty('continue_by');
});

const failing = (...paths: string[]) => {
  const answer = fetchMock.getMockImplementation()!;
  fetchMock.mockImplementation(async (url, init) => {
    const path = new URL(String(url)).pathname;
    return paths.includes(path) ? json({ detail: `${path.slice(5)}-fora` }, 503) : answer(url, init);
  });
  return () => fetchMock.mockImplementation(answer);
};
const alerts = () => [...host.querySelectorAll('[role="alert"]')].map((node) => node.textContent ?? '').join('\n');

it.each([
  ['modelos', '/api/model-options', 'model-options-fora'],
  ['contas', '/api/codex-contas', 'codex-contas-fora'],
  ['agentes', '/api/providers', 'providers-fora'],
])('a lista de %s que falha avisa e não impede salvar', async (_name, path, cause) => {
  const recover = failing(path);
  const launch = { cwd: '/projeto', provider: 'codex' as const, model: 'gravado' };
  await mount({ ...task, target: { kind: 'new', launch, worktree: false } });
  expect(alerts()).toContain(cause);
  expect(save().disabled).toBe(false);
  await act(async () => save().click());
  expect(writes[0]).toMatchObject({ target: { kind: 'new', launch, worktree: false } });

  recover();
  await act(async () => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent === m.scheduled_retry())!.click());
  for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
  expect(alerts()).toBe('');
});

it('sem conseguir ler os agentes, salva sem mandar um: o servidor decide ao gravar', async () => {
  failing('/api/providers');
  await mount({ ...task, target: { kind: 'new', launch: { cwd: '/projeto' }, worktree: false } });
  expect(alerts()).toContain('providers-fora');
  await act(async () => save().click());
  expect(writes).toHaveLength(1);
  expect((writes[0].target as { launch: object }).launch).toEqual({ cwd: '/projeto' });
});

it('a lista de conversas que falha não impede salvar a tarefa que já tem destino', async () => {
  failing('/api/sessions');
  await mount();
  expect(alerts()).toContain(m.scheduled_session());
  await act(async () => save().click());
  expect(writes[0]).toMatchObject({ target: { kind: 'session', name: 'destino', session_key: 'vida-original' } });
});

it('trocar de agente conserva a tarefa só de leitura', async () => {
  await mount({ ...task, target: { kind: 'new', launch: { cwd: '/projeto', provider: 'codex', model: 'gpt', read_only: true }, worktree: false } });
  const row = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith(`${m.scheduled_agent()}:`))!;
  await act(async () => row.click());
  const claude = [...host.querySelectorAll<HTMLElement>('button, [role="button"], [role="menuitem"]')].find((b) => b.getAttribute('aria-label') === 'Claude' || b.textContent === 'Claude')!;
  await act(async () => claude.click());
  for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
  await act(async () => save().click());
  expect((writes[0].target as { launch: object }).launch).toEqual({ cwd: '/projeto', provider: 'claude', read_only: true });
});

it('oferece o Antigravity como agente da conversa nova, com o catálogo dele', async () => {
  providers = { ...providers, antigravity: { disponivel: true } };
  await mount({ ...task, target: { kind: 'new', launch: { cwd: '/projeto' }, worktree: false } });
  const row = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith(`${m.scheduled_agent()}:`))!;
  await act(async () => row.click());
  const agy = [...host.querySelectorAll<HTMLElement>('button, [role="button"], [role="menuitem"]')].find((b) => b.getAttribute('aria-label') === 'Antigravity' || b.textContent === 'Antigravity')!;
  await act(async () => agy.click());
  for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
  expect(fetchMock.mock.calls.map(([url]) => String(url))).toContain('https://example.test/api/model-options?provider=antigravity');
  await act(async () => save().click());
  expect(writes[0]).toMatchObject({ target: { kind: 'new', launch: { cwd: '/projeto', provider: 'antigravity' } } });
});

it('oferece o OpenCode como agente da conversa nova, com o catálogo dele', async () => {
  providers = { ...providers, opencode: { disponivel: true } };
  await mount({ ...task, target: { kind: 'new', launch: { cwd: '/projeto' }, worktree: false } });
  const row = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith(`${m.scheduled_agent()}:`))!;
  await act(async () => row.click());
  const openCode = [...host.querySelectorAll<HTMLElement>('button, [role="button"], [role="menuitem"]')].find((b) => b.getAttribute('aria-label') === 'OpenCode' || b.textContent === 'OpenCode')!;
  await act(async () => openCode.click());
  for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
  expect(fetchMock.mock.calls.map(([url]) => String(url))).toContain('https://example.test/api/model-options?provider=opencode');
  await act(async () => save().click());
  expect(writes[0]).toMatchObject({ target: { kind: 'new', launch: { cwd: '/projeto', provider: 'opencode' } } });
});

it('edita o nome de Once encerrado preservando o offset e os segundos originais', async () => {
  const fixedNow = Date.parse('2026-06-15T12:00:00Z');
  vi.useFakeTimers();
  vi.setSystemTime(fixedNow);
  const at = '2027-11-01T09:00:37-03:00';
  const original: ScheduledTask = { ...task, schedule: { kind: 'once', at }, last_status: 'sent' };
  await mount(original, Date.parse('2027-11-12T12:00:00Z') - fixedNow);
  const name = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.scheduled_name()}"]`)!;
  await act(async () => { name.value = 'nome-editado'; name.dispatchEvent(new Event('input', { bubbles: true })); });
  await act(async () => save().click());
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({ name: 'nome-editado', schedule: { kind: 'once', at }, revision: 3, target: { session_key: 'vida-original' } });
});

it('sem o campo webhook do servidor, o gatilho não aparece', async () => {
  await mount();
  expect(host.textContent).not.toContain(m.scheduled_webhook());
});

const mountNew = async (saved: ScheduledTaskInput[], webhooks = { available: true, reason: null as string | null }) => act(async () => root.render(createElement(TaskEditor, {
  server, timezone: 'America/Sao_Paulo', webhooks, onSave: async (input) => { saved.push(input); }, onReload: reload, onClose: close })));
const press = async (label: string) => act(async () => [...host.querySelectorAll<HTMLElement>('button, [role="radio"], [role="switch"]')]
  .find((b) => b.textContent === label || b.getAttribute('aria-label') === label)!.click());

it('o webhook começa pelo aviso do CI, com o pedido que leva o link e o commit', async () => {
  const saved: ScheduledTaskInput[] = [];
  await mountNew(saved);
  await press(m.scheduled_webhook());
  await pick(m.scheduled_where(), m.scheduled_target_session());
  await pick(m.scheduled_session(), 'destino');
  await press(m.scheduled_create());
  expect(saved[0]).toMatchObject({ name: m.scheduled_webhook_default_name(), schedule: { kind: 'webhook', ...ciFailedTrigger() } });
  expect(saved[0].prompt).toContain('{{body.workflow_run.html_url}}');
});

it('outro serviço pede o próprio cabeçalho e o campo que identifica o repetido', async () => {
  const saved: ScheduledTaskInput[] = [];
  await mountNew(saved, { available: false, reason: 'connect_unlinked' });
  await press(m.scheduled_webhook());
  expect(host.textContent).toContain(m.scheduled_webhook_off_connect());
  await pick(m.scheduled_webhook_source(), m.scheduled_webhook_other());
  // O exemplo do CI não serve a outro serviço: sai, e a pessoa escreve o pedido.
  for (const [label, value] of [[m.scheduled_name(), 'pagamento'], [m.scheduled_prompt(), 'confira {{body}}']]) {
    const field = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`)!;
    expect(field.value).toBe('');
    await act(async () => { field.value = value; field.dispatchEvent(new Event('input', { bubbles: true })); });
  }
  await pick(m.scheduled_webhook_join(), m.scheduled_webhook_join_minutes({ minutes: 5 }));
  await pick(m.scheduled_where(), m.scheduled_target_session());
  await pick(m.scheduled_session(), 'destino');
  await press(m.scheduled_create());
  expect(saved).toHaveLength(0);
  expect(alerts()).toContain(m.scheduled_webhook_invalid_join());
  await act(async () => {
    const field = host.querySelector<HTMLInputElement>(`[aria-label="${m.scheduled_webhook_join_field()}"]`)!;
    field.value = 'body.id'; field.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await press(m.scheduled_create());
  expect(saved[0].schedule).toEqual({ kind: 'webhook', ...otherTrigger(), coalesce: { key: 'body.id', minutes: 5 } });
});

const pick = async (row: string, item: string) => {
  const button = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith(`${row}:`))!;
  await act(async () => button.click());
  const option = [...host.querySelectorAll<HTMLElement>('button, [role="button"], [role="menuitem"]')].find((b) => b.getAttribute('aria-label') === item || b.textContent === item)!;
  await act(async () => option.click());
  for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
};
const rowLabel = (row: string) => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith(`${row}:`))?.getAttribute('aria-label');

it('tarefa existente mostra a máquina fixa, sem troca', async () => {
  await act(async () => root.render(createElement(TaskEditor, { server, timezone: 'America/Sao_Paulo', task, machines: [{ id: 's', label: 'casa' }, { id: 'o', label: 'outra-maquina' }],
    onMachine: vi.fn(), onSave: async () => {}, onReload: reload, onClose: close })));
  const row = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label') === `${m.scheduled_machine()}: casa`)!;
  expect(row.disabled).toBe(true);
  expect(host.textContent).toContain(m.scheduled_machine_fixed());
});

it('tarefa nova: trocar a máquina limpa o destino, lista as sessões da outra e salva lá', async () => {
  useServers.setState({ servers: [server, other], activeId: server.id });
  const saved: Array<{ server: string; input: ScheduledTaskInput }> = [];
  function Host() {
    const [current, setCurrent] = useState<typeof server>(server);
    return createElement(TaskEditor, { server: current, timezone: 'America/Sao_Paulo', machines: [{ id: 's', label: 'casa' }, { id: 'o', label: 'outra-maquina' }],
      onMachine: (id) => setCurrent(id === other.id ? other : server), onSave: async (input) => { saved.push({ server: current.id, input }); }, onReload: reload, onClose: close });
  }
  await act(async () => root.render(createElement(Host)));
  await act(async () => {
    for (const [label, value] of [[m.scheduled_name(), 'tarefa'], [m.scheduled_prompt(), 'pedido']]) {
      const field = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`)!;
      field.value = value; field.dispatchEvent(new Event('input', { bubbles: true }));
    }
  });
  await pick(m.scheduled_where(), m.scheduled_target_session());
  await pick(m.scheduled_session(), 'destino');
  expect(rowLabel(m.scheduled_session())).toBe(`${m.scheduled_session()}: destino`);
  await pick(m.scheduled_machine(), 'outra-maquina');
  expect(rowLabel(m.scheduled_machine())).toBe(`${m.scheduled_machine()}: outra-maquina`);
  expect(rowLabel(m.scheduled_session())).toBe(`${m.scheduled_session()}: ${m.scheduled_select_session()}`);
  expect(fetchMock.mock.calls.map(([url]) => String(url))).toContain('https://other.test/api/sessions');
  await pick(m.scheduled_session(), 'remota');
  await act(async () => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent === m.scheduled_create())!.click());
  expect(saved).toEqual([{ server: 'o', input: expect.objectContaining({ name: 'tarefa', prompt: 'pedido', target: { kind: 'session', name: 'remota' } }) }]);
});

it('envia visibility quando o dono escolhe oculta ou oculta com aviso e omite quando padrão', async () => {
  const saved: ScheduledTaskInput[] = [];
  await act(async () => root.render(createElement(TaskEditor, {
    server, timezone: 'America/Sao_Paulo', onSave: async (input) => { saved.push(input); },
    onClose: () => {}, onReload: async () => {},
  })));
  await act(async () => {
    for (const [label, value] of [[m.scheduled_name(), 'backup'], [m.scheduled_prompt(), 'confira o backup']]) {
      const field = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`)!;
      field.value = value; field.dispatchEvent(new Event('input', { bubbles: true }));
    }
  });
  await pick(m.scheduled_where(), m.scheduled_target_session());
  await pick(m.scheduled_session(), 'destino');
  await act(async () => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent === m.scheduled_create())!.click());
  expect(saved[0]).not.toHaveProperty('visibility');
  const notifyBtn = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent === m.scheduled_visibility_hidden_notify())!;
  expect(notifyBtn).toBeTruthy();
  await act(async () => notifyBtn.click());
  await act(async () => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent === m.scheduled_create())!.click());
  expect(saved[1]).toEqual(expect.objectContaining({ name: 'backup', visibility: 'hidden_notify' }));
});
