// @vitest-environment happy-dom
import { act, createElement, createRef, useImperativeHandle, type ReactNode, type Ref } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, expect, it, vi } from 'vitest';
import type { ChatEvent } from '@hangar/core';
import { CallLoadContext, type CallLoads } from './workDetail';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const env = vi.hoisted(() => ({
  servers: [] as { id: string }[], memoryServer: null as { id: string } | null, push: (..._a: unknown[]) => {}, bash: null as string | null,
  projects: [] as { id: string; label: string; path?: string; dir: string }[],
  places: null as null | (() => Promise<unknown>), dismiss: null as null | (() => void),
}));
vi.mock('../../stores/servers', () => ({ useServers: (select: (state: unknown) => unknown) => select({ servers: env.servers }) }));
vi.mock('../../features/privateMemory/useMemoryPage', () => ({ useMemoryServer: () => env.memoryServer, memoryServerNow: () => env.memoryServer }));
vi.mock('@hangar/core', async (original) => ({ ...(await original<object>()), getBashOutput: async () => env.bash,
  memoryPlaces: async () => (env.places ? env.places() : { projects: env.projects }) }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ ref, children, onDismiss }: { ref: Ref<unknown>; children: ReactNode; onDismiss?: () => void }) => {
  env.dismiss = onDismiss ?? null;
  useImperativeHandle(ref, () => ({ present: async () => {}, dismiss: async () => { onDismiss?.(); } }));
  return createElement('div', null, children);
} }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { erro: vi.fn(), ok: vi.fn(), aviso: vi.fn() } }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn(async () => true) }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: (...a: unknown[]) => env.push(...a) }) }));
vi.mock('../AssistantBubble', () => ({ mkMarkdownStyle: () => ({ paragraph: {}, list: {} }) }));
vi.mock('react-native-enriched-markdown', () => ({
  EnrichedMarkdownText: ({ markdown }: { markdown: string }) => createElement('span', { 'data-md': '1' }, markdown),
}));

import * as Clipboard from 'expo-clipboard';
import { toast } from '../../ui/Toast';
import { ToolDetailSheet, type ToolDetailHandle } from './ToolDetailSheet';
import * as m from '@hangar/core/src/paraglide/messages';

let root: ReturnType<typeof createRoot> | null = null;
afterEach(() => {
  if (root) act(() => root!.unmount());
  root = null;
  Object.assign(env, { servers: [], memoryServer: null, push: () => {}, bash: null, projects: [], places: null, dismiss: null });
  vi.clearAllMocks();
});

async function open(use: ChatEvent, result: ChatEvent | null, props: { sessionName?: string; serverId?: string; cwd?: string } = {}) {
  const ref = createRef<ToolDetailHandle>();
  const container = document.createElement('div');
  root = createRoot(container);
  await act(async () => root!.render(createElement(ToolDetailSheet, { ref, resultOf: () => result, ...props })));
  await act(async () => ref.current!.abrir(use));
  return container;
}

const button = (container: HTMLElement, label: string) => container.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);

it('cada trecho do patch recebe seu arquivo, inclusive vários trechos do mesmo arquivo', async () => {
  const patch = `*** Begin Patch
*** Update File: /repo/first.ts
@@
-oldFirst
+newFirst
@@
-oldAgain
+newAgain
*** Add File: /repo/second.ts
+newSecond
*** End Patch`;
  const use: ChatEvent = { id: 'patch', kind: 'tool_use', tool_name: 'apply_patch', tool_input: {
    patch, file_path: ['/repo/first.ts', '/repo/second.ts'],
  } };
  const container = await open(use, { id: 'result', kind: 'tool_result', result: 'ok' });
  const paths = [...container.querySelectorAll('span')].filter((el) => el.textContent?.startsWith('/repo/'));
  expect(paths.map((el) => el.textContent)).toEqual(['/repo/first.ts', '/repo/second.ts']);
  expect(paths[0].parentElement!.textContent).toContain('newFirst');
  expect(paths[0].parentElement!.textContent).toContain('newAgain');
  expect(paths[1].parentElement!.textContent).toContain('newSecond');
});

it('Bash mostra o código de saída na etiqueta e a saída sem a linha do código', async () => {
  const use: ChatEvent = { id: 'shell', kind: 'tool_use', tool_name: 'Bash', tool_input: { command: 'false', description: 'Testa o falso' } };
  const container = await open(use, { id: 'result', kind: 'tool_result', result: 'Exit code 2\nboom', is_error: true });
  const text = container.textContent ?? '';
  expect(text).toContain(m.mobile_tool_sheet_exit_failed({ n: 2 }));
  expect(text).toContain('Testa o falso');
  expect(text).toContain('$ false');
  expect(text).toContain('boom');
  expect(text).not.toContain('Exit code 2');
});

it('chamada cortada busca o inteiro na folha, deixa repetir a falha e mostra o que chegou', async () => {
  const cut: [ChatEvent, ChatEvent] = [{ id: 'c', kind: 'tool_use', tool_use_id: 'c', tool_name: 'REPL', tool_input: { code: 'const começo' }, lite: {} },
    { id: 'r', kind: 'tool_result', tool_use_id: 'c', result: null, lite: { result_lines: 2 } }];
  const whole: [ChatEvent, ChatEvent] = [{ ...cut[0], tool_input: { code: 'const começo = await fim();' }, lite: undefined }, { ...cut[1], result: 'primeira\nsegunda', lite: undefined }];
  const load = vi.fn(), ref = createRef<ToolDetailHandle>(), container = document.createElement('div');
  root = createRoot(container);
  const show = ([use, result]: [ChatEvent, ChatEvent], loads: CallLoads = {}) => act(async () => root!.render(createElement(CallLoadContext.Provider, { value: { loads, load } },
    createElement(ToolDetailSheet, { ref, resultOf: () => result, callOf: () => use }))));
  const retry = () => [...container.querySelectorAll('button')].find((b) => b.textContent === m.mobile_work_failed());
  await show(cut);
  await act(async () => ref.current!.abrir(cut[0]));
  expect(load).toHaveBeenCalledExactlyOnceWith(cut[0]);
  expect(container.textContent).not.toContain('const começo');
  await show(cut, { c: 'failed' });
  await act(async () => retry()!.click());
  expect(load).toHaveBeenCalledTimes(2);
  await show(whole);
  expect(retry()).toBeUndefined();
  expect(container.textContent).toContain('await fim()');
  expect(container.textContent).toContain('segunda');
});

const saved = JSON.stringify({
  note: { id: 'decisoes/cartao', revision: 2, title: 'Cartão discreto no chat', body: 'Chamadas de memória aparecem amigáveis. O resto **fica** aqui.',
    kind: 'decision', evidence: 'Conversa de hoje', pinned: false, validity: 'current', updated_at: '2026-12-17T16:21:00Z', links: [], backlinks: [] },
  related: [{ id: 'pessoal:estilo', title: 'Estilo das telas', layer: 'pessoal', link: '../x.md' }],
});
const memoryUse: ChatEvent = { id: 'mem', kind: 'tool_use', tool_name: 'mcp__hangar__memory_save', tool_input: { title: 'Cartão discreto no chat', body: 'x' } };
const memoryResult: ChatEvent = { id: 'r', kind: 'tool_result', result: saved };

it('memória guardada mostra título, frase e corpo, sem o JSON', async () => {
  const container = await open(memoryUse, memoryResult);
  const text = container.textContent ?? '';
  expect(text).toContain(m.mobile_tool_sheet_kind_memory().toLocaleUpperCase());
  expect(text).toContain(m.mobile_tool_sheet_saved());
  expect(text).toContain('Cartão discreto no chat');
  expect(text).toContain('Chamadas de memória aparecem amigáveis.');
  expect(container.querySelector('[data-md]')?.textContent).toBe('Chamadas de memória aparecem amigáveis. O resto **fica** aqui.');
  expect(text).toContain(m.mobile_tool_sheet_linked());
  expect(text).toContain('Estilo das telas');
  expect(text).toContain(m.mobile_tool_sheet_version({ n: 2 }));
  expect(text).not.toContain('"note"');
  expect(button(container, m.mobile_tool_sheet_open_memory())).not.toBeNull();
});

it('sem servidor, Abrir na Memória fica desligado e não fala de outro servidor', async () => {
  const container = await open(memoryUse, memoryResult);
  const open_ = button(container, m.mobile_tool_sheet_open_memory())!;
  expect(open_.disabled).toBe(true);
  await act(async () => open_.click());
  expect(toast.erro).not.toHaveBeenCalled();
  expect(container.querySelector('button[aria-label^="Estilo das telas"]')).toBeNull();
});

it('linha da nota ligada lê título e detalhe juntos', async () => {
  env.servers = [{ id: 'srv' }];
  env.memoryServer = { id: 'srv' };
  const container = await open(memoryUse, memoryResult, { serverId: 'srv' });
  expect(container.querySelector('button[aria-label^="Estilo das telas, "]')).not.toBeNull();
});

it('cópia recusada mostra o erro e deixa o aviso no log', async () => {
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
  vi.mocked(Clipboard.setStringAsync).mockRejectedValueOnce(new Error('sem área de transferência'));
  const container = await open(memoryUse, memoryResult);
  await act(async () => button(container, m.mobile_tool_sheet_copy())!.click());
  expect(toast.erro).toHaveBeenCalledWith('sem área de transferência');
  expect(warn).toHaveBeenCalledWith('ToolDetailSheet: copy failed', expect.any(Error));
  warn.mockRestore();
});

it('nota sem projeto conhecido avisa antes de ir para a Memória', async () => {
  env.servers = [{ id: 'srv' }];
  env.memoryServer = { id: 'srv' };
  env.projects = [{ id: 'p-1', label: 'outro', path: '/outro', dir: '/mem/p-1' }];
  const pushes: unknown[] = [];
  env.push = (arg) => { pushes.push(arg); };
  const project = JSON.stringify({ ...JSON.parse(saved), note: { ...JSON.parse(saved).note, layer: 'projeto' } });
  const container = await open({ ...memoryUse, tool_name: 'mcp__hangar__memory_read' }, { id: 'r', kind: 'tool_result', result: project },
    { serverId: 'srv', cwd: '/repo' });
  await act(async () => button(container, m.mobile_tool_sheet_open_memory())!.click());
  expect(toast.aviso).toHaveBeenCalledWith(m.mobile_tool_sheet_project_not_found());
  expect(pushes).toEqual(['/config/memoria']);
});

it('nota ligada de projeto sem projeto nem pasta da sessão fica sem toque', async () => {
  env.servers = [{ id: 'srv' }];
  env.memoryServer = { id: 'srv' };
  const result = JSON.stringify({ ...JSON.parse(saved), related: [{ id: 'proj-x', title: 'Nota do projeto', layer: 'projeto', link: '../y.md' }] });
  const container = await open(memoryUse, { id: 'r', kind: 'tool_result', result }, { serverId: 'srv' });
  const row = container.querySelector('[aria-label^="Nota do projeto"]');
  expect(row).not.toBeNull();
  expect(row!.tagName).not.toBe('BUTTON');
  expect(row!.getAttribute('role')).not.toBe('button');
});

it('Bruto mostra a entrada e a saída cruas', async () => {
  const container = await open(memoryUse, memoryResult);
  await act(async () => button(container, m.mobile_tool_sheet_raw())!.click());
  const text = container.textContent ?? '';
  expect(text).toContain(saved);
  expect(text).toContain('"title": "Cartão discreto no chat"');
  expect(button(container, m.mobile_tool_sheet_formatted())).not.toBeNull();
});

it('JSON de outra ferramenta sai organizado em campo e valor e em linhas', async () => {
  const use: ChatEvent = { id: 's', kind: 'tool_use', tool_name: 'mcp__hangar__sessions', tool_input: { grupo: 'todos' } };
  const data = { total: 2, sessions: [{ name: 'hangar-assistente', state: 'parada', provider: 'Claude' }] };
  const container = await open(use, { id: 'r', kind: 'tool_result', result: JSON.stringify([{ type: 'text', text: JSON.stringify(data) }]) });
  const spans = [...container.querySelectorAll('span')].map((s) => s.textContent);
  expect(spans).toContain('total');
  expect(spans).toContain('2');
  expect(spans).toContain('hangar-assistente');
  expect(spans).toContain('parada · Claude');
  expect(container.textContent).not.toContain('{"total"');
  expect(container.textContent).toContain(m.mobile_tool_sheet_kind_hangar().toLocaleUpperCase());
});

it('Bash sem código de saída na saída diz só que terminou, sem inventar o 0', async () => {
  const use: ChatEvent = { id: 'ok', kind: 'tool_use', tool_name: 'Bash', tool_input: { command: 'true' } };
  const container = await open(use, { id: 'r', kind: 'tool_result', result: 'pronto' });
  const text = container.textContent ?? '';
  expect(text).toContain(m.mobile_tool_sheet_done());
  expect(text).not.toContain(m.mobile_tool_sheet_exit_ok({ n: 0 }));
});

it('comando em lista de argumentos aparece como linha de comando', async () => {
  const use: ChatEvent = { id: 'sh', kind: 'tool_use', tool_name: 'shell', tool_input: { command: ['bash', '-lc', 'ls'] } };
  const container = await open(use, { id: 'r', kind: 'tool_result', result: 'a.txt' });
  expect(container.textContent).toContain('$ bash -lc ls');
});

it('saída ao vivo mostra as últimas linhas com o aviso das ocultas em cima', async () => {
  env.servers = [{ id: 'srv' }];
  env.bash = Array.from({ length: 30 }, (_, i) => `linha ${i + 1}`).join('\n');
  const use: ChatEvent = { id: 'live', kind: 'tool_use', tool_name: 'Bash', tool_input: { command: 'npm test' } };
  const container = await open(use, null, { sessionName: 's', serverId: 'srv' });
  await act(async () => { await Promise.resolve(); });
  const text = container.textContent ?? '';
  expect(text).toContain('linha 30');
  expect(text).not.toContain('linha 10\n');
  expect(text).not.toMatch(/linha 1(?!\d)/);
  const notice = text.indexOf(m.mobile_tool_sheet_hidden_lines_above({ n: 10 }));
  expect(notice).toBeGreaterThanOrEqual(0);
  expect(notice).toBeLessThan(text.indexOf('linha 11'));
});

it('resultado em texto que não é JSON sai em mono, não em markdown', async () => {
  const use: ChatEvent = { id: 'o', kind: 'tool_use', tool_name: 'mcp__outro__status', tool_input: {} };
  const container = await open(use, { id: 'r', kind: 'tool_result', result: '# não é título\n* nem lista' });
  expect(container.querySelector('[data-md]')).toBeNull();
  expect(container.textContent).toContain('# não é título');
});

it('campo de texto com quebra de linha no JSON sai em mono', async () => {
  const use: ChatEvent = { id: 'o', kind: 'tool_use', tool_name: 'mcp__outro__log', tool_input: {} };
  const container = await open(use, { id: 'r', kind: 'tool_result', result: JSON.stringify({ log: '# a\n* b' }) });
  expect(container.querySelector('[data-md]')).toBeNull();
  expect(container.textContent).toContain('# a');
});

it('nota com o projeto no resultado mostra o nome dele e abre esse projeto na Memória', async () => {
  env.servers = [{ id: 'srv' }];
  env.memoryServer = { id: 'srv' };
  const pushes: unknown[] = [];
  env.push = (arg) => { pushes.push(arg); };
  env.projects = [{ id: 'p-9', label: 'hangar', dir: '/mem/p-9' }];
  const result = JSON.stringify({ ...JSON.parse(saved), project: { id: 'p-9', label: 'hangar' } });
  const container = await open({ ...memoryUse, tool_name: 'mcp__hangar__memory_read' }, { id: 'r', kind: 'tool_result', result }, { serverId: 'srv' });
  expect(container.textContent).toContain(m.native_tool_memory_layer_project({ projeto: 'hangar' }));
  await act(async () => button(container, m.mobile_tool_sheet_open_memory())!.click());
  expect(pushes).toEqual([{ pathname: '/config/memoria-note', params: { place: 'projeto:p-9', id: 'decisoes/cartao', name: 'hangar', dir: '/mem/p-9', server: 'srv' } }]);
});

/** Nota de projeto cujo `memoryPlaces` fica esperando até `release`. */
async function openWaiting() {
  env.servers = [{ id: 'srv' }];
  env.memoryServer = { id: 'srv' };
  const pushes: unknown[] = [];
  env.push = (arg) => { pushes.push(arg); };
  let release: () => void = () => {};
  env.places = () => new Promise((resolve) => { release = () => resolve({ projects: [{ id: 'p-9', label: 'hangar', dir: '/mem/p-9' }] }); });
  const result = JSON.stringify({ ...JSON.parse(saved), project: { id: 'p-9', label: 'hangar' } });
  const container = await open({ ...memoryUse, tool_name: 'mcp__hangar__memory_read' }, { id: 'r', kind: 'tool_result', result }, { serverId: 'srv' });
  await act(async () => button(container, m.mobile_tool_sheet_open_memory())!.click());
  return { pushes, release: () => act(async () => release()) };
}

it('servidor ativo trocado durante a abertura não abre a nota em outro servidor', async () => {
  const { pushes, release } = await openWaiting();
  env.memoryServer = { id: 'outro' };
  await release();
  expect(pushes).toEqual([]);
  expect(toast.erro).toHaveBeenCalledWith(m.mobile_tool_sheet_memory_other_server());
});

it('folha fechada à mão durante a abertura não navega depois', async () => {
  const { pushes, release } = await openWaiting();
  act(() => env.dismiss!());
  await release();
  expect(pushes).toEqual([]);
  expect(toast.erro).not.toHaveBeenCalled();
});

it('Copiar de comando que ainda roda leva a saída ao vivo, nos dois modos', async () => {
  env.servers = [{ id: 'srv' }];
  env.bash = 'compilando...';
  const use: ChatEvent = { id: 'live', kind: 'tool_use', tool_name: 'Bash', tool_input: { command: 'npm test' } };
  const container = await open(use, null, { sessionName: 's', serverId: 'srv' });
  await act(async () => { await Promise.resolve(); });
  await act(async () => button(container, m.mobile_tool_sheet_copy())!.click());
  expect(Clipboard.setStringAsync).toHaveBeenLastCalledWith('compilando...');
  await act(async () => button(container, m.mobile_tool_sheet_raw())!.click());
  await act(async () => button(container, m.mobile_tool_sheet_copy())!.click());
  expect(Clipboard.setStringAsync).toHaveBeenLastCalledWith(`${JSON.stringify({ command: 'npm test' }, null, 2)}\n\ncompilando...`);
});

it('NotebookRead mostra o arquivo do notebook_path', async () => {
  const use: ChatEvent = { id: 'nb', kind: 'tool_use', tool_name: 'NotebookRead', tool_input: { notebook_path: '/repo/a.ipynb' } };
  const container = await open(use, { id: 'r', kind: 'tool_result', result: 'célula' }, { cwd: '/repo' });
  expect(container.textContent).toContain('a.ipynb');
});
