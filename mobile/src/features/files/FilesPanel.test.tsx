// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as core from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('@hangar/core', async (importOriginal) => ({
  ...await importOriginal<typeof import('@hangar/core')>(),
  listFiles: vi.fn(), readFile: vi.fn(), pathDiff: vi.fn(), writeFile: vi.fn(),
}));
const servers = vi.hoisted(() => ({ ready: true, servers: [{ id: 'srv', label: 'Casa', baseUrl: 'https://casa.test', token: 't' }] }));
vi.mock('../../stores/servers', () => ({
  useServers: Object.assign((select: (s: typeof servers) => unknown) => select(servers), { getState: () => servers }),
}));
vi.mock('../../chat/AssistantBubble', () => ({ mkMarkdownStyle: () => ({}) }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: () => null }));
vi.mock('../../chat/tools/EditDiff', () => ({ EditDiff: () => null }));
vi.mock('../attachments/DocumentViewer', () => ({ PdfReader: () => null }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));

import { FilesPanel } from './FilesPanel';
import { _resetFilesForTests } from './filesStore';

let container: HTMLDivElement;
let root: Root;

const button = (text: string) => [...container.querySelectorAll('button')].find((b) => b.textContent?.trim() === text)!;
const click = (text: string) => act(async () => button(text).click());
const editor = () => container.querySelector('textarea');
const mountPanel = () => act(async () => {
  root = createRoot(container);
  root.render(createElement(FilesPanel, { serverId: 'srv', name: 'fixture' }));
});

async function type(text: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(editor(), text);
    editor()!.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

beforeEach(async () => {
  _resetFilesForTests();
  vi.mocked(core.listFiles).mockResolvedValue({ truncated: false,
    entries: ['a.txt', 'b.txt'].map((name) => ({ name, path: name, is_dir: false })) } as never);
  vi.mocked(core.readFile).mockImplementation(async (_name, path) => ({ path, text: `texto de ${path}`, size: 1, truncated: false, digest: 'd1' }));
  vi.mocked(core.pathDiff).mockResolvedValue({ path: '', diff: '', truncated: false } as never);
  container = document.body.appendChild(document.createElement('div'));
  await mountPanel();
  await click('a.txt');
  await click(m.arq_editar());
  await type('meu texto');
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

it('trocar de aba não perde o texto não salvo', async () => {
  await click(m.arq_buscar());
  expect(editor()?.value).not.toBe('meu texto');
  await click('a.txt');
  expect(editor()?.value).toBe('meu texto');
  expect(container.textContent).toContain(m.arq_nao_salvo());
});

it('escolher outro arquivo não perde nem mistura o texto não salvo', async () => {
  await click(m.arq_aba());
  await click('b.txt');
  expect(container.textContent).not.toContain('meu texto');
  expect(editor()?.value ?? '').not.toBe('meu texto');
  await click(m.arq_aba());
  await click('a.txt');
  expect(editor()?.value).toBe('meu texto');
});

it('reabrir a folha volta ao editor com o texto, e descartar o apaga', async () => {
  await act(async () => root.unmount());
  await mountPanel();
  await click('a.txt');
  expect(editor()?.value).toBe('meu texto');
  await click(m.arq_descartar());
  expect(editor()).toBeNull();
  await click(m.arq_editar());
  expect(editor()?.value).toBe('texto de a.txt');
});
