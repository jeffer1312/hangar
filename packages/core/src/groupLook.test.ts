import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { getGroupTag, setGroupTag } from './api';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import { formataErro } from './errosApi';
import { _limparEsfriamentoParaTestes } from './esfriamento';
import { currentToolLabel, currentToolMessage, currentToolParts } from './format';
import { configureLocale } from './i18n';
import { headerTag, trimGroupPrefix } from './pairGroups';
import type { Server } from './servers';
import { GROUP_PALETTE, GROUP_TAG_MAX, groupColor, groupTagLabelOk, TAG_COLOR_HEX, tagHex } from './tags';
import { ROW_OPTIONS, ROW_OPTIONS_ON_BY_DEFAULT, TABS_ROW_OPTIONS, type CurrentTool, type GroupTag } from './types';
import fixtures from './groupLook.fixtures.json';

type FixtureRow = { server: string; pair_owner?: string; pair_tag?: GroupTag | null };
const asRow = ({ server, ...rest }: FixtureRow) => ({ serverId: server, ...rest });

describe('cor do grupo (casos compartilhados com o nativo)', () => {
  it('paleta automática na ordem do contrato, sem âmbar nem laranja', () => {
    expect(GROUP_PALETTE).toEqual(fixtures.palette);
    expect(GROUP_PALETTE).not.toContain('amber');
    expect(GROUP_PALETTE).not.toContain('orange');
  });

  it.each(fixtures.colors.map((c) => [`${c.gid}/${c.color}`, c] as const))('%s', (_name, c) => {
    expect(groupColor(c.gid, c.color === null ? null : { label: null, color: c.color as GroupTag['color'] })).toBe(c.expected);
  });

  it('o tom de cada chave é o das etiquetas', () => {
    expect(tagHex(groupColor('a', null))).toBe(TAG_COLOR_HEX.green);
  });
});

describe('trimGroupPrefix (casos compartilhados com o nativo)', () => {
  it.each(fixtures.trim.map((c) => [`${c.name} / ${c.code}`, c] as const))('%s', (_name, c) => {
    expect(trimGroupPrefix(c.name, c.code)).toBe(c.expected);
  });
});

describe('atividade atual', () => {
  beforeEach(() => configureLocale({ getLocale: () => 'pt' }));

  it.each(fixtures.currentTool.map((c) => [`${c.tool.family}/${c.tool.target}`, c] as const))('%s', (_name, c) => {
    expect(currentToolMessage(c.tool as CurrentTool)).toEqual({ key: c.key, params: c.params });
  });

  it('o rótulo sai no idioma do app', () => {
    expect(currentToolLabel({ family: 'edit', name: 'Edit', target: 'app.rs' })).toBe('Editando app.rs');
    expect(currentToolLabel({ family: 'search', name: 'Grep', target: null })).toBe('Buscando');
    configureLocale({ getLocale: () => 'en' });
    expect(currentToolLabel({ family: 'agent', name: 'Agent', target: 'Explore' })).toBe('Delegating to Explore');
  });

  it('partido em volta do alvo, o rótulo continua o mesmo', () => {
    expect(currentToolParts({ family: 'edit', name: 'Edit', target: 'app.rs' })).toEqual({ before: 'Editando ', target: 'app.rs', after: '' });
    expect(currentToolParts({ family: 'search', name: 'Grep', target: null })).toEqual({ before: 'Buscando', target: '', after: '' });
  });
});

describe('etiqueta do cabeçalho (casos compartilhados com o nativo)', () => {
  it.each(fixtures.headerTag.map((c) => [c.name, c] as const))('%s', (_name, c) => {
    const ids = (c as { identities?: Record<string, string> }).identities ?? fixtures.defaultIdentities;
    expect(headerTag(c.rows.map((r) => asRow(r as FixtureRow)), new Map(Object.entries(ids)))).toEqual(c.expected);
  });
});

describe('texto da etiqueta do grupo', () => {
  it('até 12 caracteres Unicode, sem quebra de linha nem controle', () => {
    expect(GROUP_TAG_MAX).toBe(12);
    expect(groupTagLabelOk('API')).toBe(true);
    expect(groupTagLabelOk('')).toBe(true);
    expect(groupTagLabelOk('abcdefghijkl')).toBe(true);
    expect(groupTagLabelOk('abcdefghijklm')).toBe(false);
    expect(groupTagLabelOk('😀'.repeat(12))).toBe(true);
    expect(groupTagLabelOk('a\nb')).toBe(false);
    expect(groupTagLabelOk('a\u0007')).toBe(false);
  });
});

describe('opções da lista', () => {
  it('as dez chaves do contrato; as abas oferecem quatro e só "quem espera sobe" nasce ligada', () => {
    expect(ROW_OPTIONS).toEqual(['group_colors', 'machine_remote_only', 'group_rows_trim', 'row_ask_fill', 'collapsed_summary',
      'filter_chips', 'row_compact', 'collapse_all', 'current_tool', 'waiting_on_top']);
    expect(ROW_OPTIONS_ON_BY_DEFAULT).toEqual(['waiting_on_top']);
    expect(TABS_ROW_OPTIONS).toEqual(['group_colors', 'group_rows_trim', 'row_ask_fill', 'current_tool']);
  });
});

describe('rota da etiqueta do grupo', () => {
  const server: Server = { id: 'a', label: 'casa', baseUrl: 'https://a.test:8765', token: 't' };
  const fetchMock = vi.fn<typeof fetch>();
  beforeEach(() => {
    configureLocale({ getLocale: () => 'pt' });
    _limparEsfriamentoParaTestes();
    fetchMock.mockReset();
    vi.stubGlobal('fetch', fetchMock);
    configureApi({ getBaseUrl: () => 'https://active.test', getToken: () => 'active-token',
      origin: null, onUnauthorized: () => { throw new Error('unexpected-logout'); }, createEventSource: vi.fn() });
  });
  afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks(); _resetApiEnvForTests(); });

  it('PUT no nome da sessão com label e cor; devolve a etiqueta e a versão', async () => {
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ tag: { label: 'API', color: 'blue' }, version: 4 }), { status: 200 }));
    expect(await setGroupTag('front web', { label: 'API', color: 'blue' }, server)).toEqual({ tag: { label: 'API', color: 'blue' }, version: 4 });
    const [url, init] = fetchMock.mock.calls[0];
    expect(String(url)).toBe('https://a.test:8765/api/sessions/front%20web/pair/tag');
    expect(init?.method).toBe('PUT');
    expect(JSON.parse(init?.body as string)).toEqual({ label: 'API', color: 'blue' });
  });

  it('servidor sem a rota (404 sem código, 405) = null', async () => {
    fetchMock.mockResolvedValueOnce(new Response('', { status: 404 }));
    expect(await setGroupTag('x', { label: null, color: null }, server)).toBeNull();
    fetchMock.mockResolvedValueOnce(new Response('', { status: 405 }));
    expect(await setGroupTag('x', { label: null, color: null }, server)).toBeNull();
  });

  it('getGroupTag: a etiqueta do grupo; servidor sem o campo = undefined', async () => {
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ gid: 'g1', tag: { label: 'API', color: 'blue' } }), { status: 200 }));
    expect(await getGroupTag('front web', server)).toEqual({ label: 'API', color: 'blue' });
    expect(String(fetchMock.mock.calls[0][0])).toBe('https://a.test:8765/api/sessions/front%20web/group');
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ gid: 'g1', tag: null }), { status: 200 }));
    expect(await getGroupTag('x', server)).toBeNull();
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ gid: 'g1' }), { status: 200 }));
    expect(await getGroupTag('x', server)).toBeUndefined();
  });

  it('recusa com código sobe, e o código vira frase', async () => {
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ detail: { code: 'erro_sem_grupo', msg: 'x' } }), { status: 404 }));
    await expect(setGroupTag('x', { label: 'a', color: null }, server)).rejects.toMatchObject({ status: 404, code: 'erro_sem_grupo' });
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ detail: { code: 'erro_grupo_dono_antigo', msg: 'x' } }), { status: 409 }));
    await expect(setGroupTag('x', { label: 'a', color: null }, server)).rejects.toMatchObject({ status: 409, code: 'erro_grupo_dono_antigo' });
    for (const code of ['erro_grupo_cor_invalida', 'erro_grupo_etiqueta_invalida', 'erro_sem_grupo', 'erro_grupo_dono_antigo']) {
      expect(formataErro({ code, msg: 'cru' })).not.toBe('cru');
    }
  });
});
