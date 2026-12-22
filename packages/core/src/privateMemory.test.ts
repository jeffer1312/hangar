import { expect, it, vi } from 'vitest';
import { syncProblem, type MemorySync } from './memorySync';
import { claudeModelOf, claudeModelPatch, hasClaudeVersions, memoryCorrection, memorySettings, memorySemanticDescription, memorySemanticFailing, memoryRefused, memoryUnreadable, memoryClaudeSkipped, projectMemory } from './privateMemory';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import { errorText } from './errosApi';
import * as m from './paraglide/messages';
import { intlLocale } from './i18n';
import { memoryActivity, memoryActivityLine, memoryDayText, memoryEvidenceText, memoryPlace, memoryPlaceName, memoryPlaces, memoryStats, memoryUsesText,
  projectPlace, teamDraftExists, tildePath, memoryClaudeImport, memoryClaudeSources, type MemoryPlaces, type MemoryStats } from './privateMemory';

it('corrigir preserva a revisão, evidência e classificação, sem copiar o índice', () => {
  const note = {id:'a',revision:3,title:'X',body:'antiga',pinned:true,kind:'decision' as const,validity:'current' as const,evidence:'fonte',links:['b'],backlinks:[],updated_at:'2026-12-10T12:00:00Z'};
  expect(memoryCorrection(note,'Y','nova')).toEqual({id:'a',expected_revision:3,title:'Y',body:'nova',pinned:true,kind:'decision',validity:'current',evidence:'fonte'});
});

it('modelo do Claude: servidor antigo fica sem a escolha, e trocar de modelo só mantém o esforço que o novo aceita', () => {
  const options = [
    { id: 'sonnet', label: 'Sonnet 5.6', name: 'Sonnet 5.6', latest: true, efforts: ['low', 'high'] },
    { id: 'claude-haiku-4-5', label: 'Haiku 4.5', name: 'Haiku 4.5', latest: false, efforts: [] },
  ];
  expect(hasClaudeVersions(options)).toBe(true);
  expect(hasClaudeVersions([{ id: 'haiku', label: 'Haiku' }])).toBe(false);
  expect(hasClaudeVersions(undefined)).toBe(false);
  expect(claudeModelPatch(options, 'sonnet', 'high')).toEqual({ model: 'sonnet' });
  expect(claudeModelPatch(options, 'claude-haiku-4-5', 'high')).toEqual({ model: 'claude-haiku-4-5', effort: '' });
  expect(claudeModelPatch(options, 'claude-haiku-4-5', null)).toEqual({ model: 'claude-haiku-4-5' });
  expect(claudeModelOf(options, 'claude-opus-4-1')).toMatchObject({ name: 'Opus 4.1', latest: false });
});

it('confere a ativação, recusa o servidor antigo e envia a revisão correta ao salvar', async () => {
  const server = { id: 'demo', baseUrl: 'https://memory.test', label: 'Teste', token: 'owner' };
  const config = { enabled: true, generation: 1, capture_since: 1, summary: 'manual', api_available: false };
  const note = { id: 'a', revision: 1, title: 'A', body: 'Texto', kind: 'note' as const, evidence: null,
    pinned: false, validity: 'current' as const, updated_at: '2026-12-10' };
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  const fetch = vi.spyOn(globalThis, 'fetch');
  try {
    fetch.mockResolvedValueOnce(new Response('{}', { status: 404 }));
    await expect(memorySettings(server)).rejects.toMatchObject({ status: 404 });
    fetch.mockResolvedValueOnce(Response.json(config));
    expect((await memorySettings(server, { enabled: true })).enabled).toBe(true);
    expect(fetch.mock.calls.at(-1)?.[0]).toBe('https://memory.test/api/memory/config');
    expect(fetch.mock.calls.at(-1)?.[1]?.method).toBe('PUT');
    expect(JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body))).toEqual({ enabled: true });
    // A busca e o primeiro pedido são uma escolha só, para todos os projetos.
    fetch.mockResolvedValueOnce(Response.json({ ...config, semantic: true, first_prompt: true }));
    expect((await memorySettings(server, { enabled: true, semantic: true, first_prompt: true })).semantic).toBe(true);
    expect(JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body))).toEqual({ enabled: true, semantic: true, first_prompt: true });
    const identity = { session: 'sessao', lifecycle_id: 'vida' };
    const api = projectMemory(server, identity);
    fetch.mockResolvedValueOnce(Response.json({ notes: [], paused: false, scope_id: 'original' }));
    await api.search('');
    fetch.mockResolvedValueOnce(Response.json({ note, scope_id: 'original' }));
    const created = await api.save(memoryCorrection(null, 'A', 'Texto'));
    expect(JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body))).toEqual({ ...identity, scope_id: 'original', action: 'save', note: { title: 'A', body: 'Texto' } });
    fetch.mockResolvedValueOnce(Response.json({ scope_id: 'original', note: { ...note, revision: 2, body: 'Correção' } }));
    await api.save(memoryCorrection(created.note, 'A', 'Correção'));
    const [path, init] = fetch.mock.calls.at(-1)!;
    expect(path).toBe('https://memory.test/api/memory');
    expect(init?.method).toBe('POST');
    expect(JSON.parse(String(init?.body))).toEqual({ ...identity, scope_id: 'original', action: 'save', note: {
      title: 'A', body: 'Correção', id: 'a', expected_revision: 1, evidence: null, pinned: false, validity: 'current', kind: 'note',
    } });
  } finally {
    fetch.mockRestore();
    _resetApiEnvForTests();
  }
});

it('recusa a troca de escopo com notas abertas e prende a escrita ao primeiro projeto', async () => {
  const server = { id: 'demo', baseUrl: 'https://memory.test', label: 'Teste', token: 'owner' };
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  const fetch = vi.spyOn(globalThis, 'fetch');
  try {
    const session = { session: 'agente', lifecycle_id: 'vida' };
    const api = projectMemory(server, session);
    fetch.mockResolvedValueOnce(Response.json({ notes: [], paused: false, scope_id: 'primeiro' }));
    await api.search('');
    fetch.mockResolvedValueOnce(Response.json({ paused: true, scope_id: 'primeiro' }));
    await api.pause(true);
    expect(JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body))).toEqual({
      ...session, action: 'pause', paused: true, scope_id: 'primeiro',
    });
    fetch.mockResolvedValueOnce(Response.json({ notes: [], scope_id: 'outro' }));
    await expect(api.search('')).rejects.toMatchObject({ code: 'memory_scope_changed' });
  } finally {
    fetch.mockRestore();
    _resetApiEnvForTests();
  }
});

it('distingue a ausência de chave da busca desligada', () => {
  const status = {enabled:false, available:false, state:'off' as const, indexed:0, total:0, profile:'qwen', consent_id:'aceite'};
  expect(memorySemanticDescription(status)).toBe(m.memory_semantic_no_key());
  expect(memorySemanticDescription({...status, available:true})).toBe(m.memory_semantic_off());
});

it('consulta o progresso da busca só no projeto aberto pela busca', async () => {
  const server = { id: 'demo', baseUrl: 'https://memory.test', label: 'Teste', token: 'owner' };
  const scope = { session:'agente', lifecycle_id:'vida' };
  const semantic = {enabled:true, available:true, state:'indexing', indexed:0, total:2, profile:'qwen', consent_id:'aceite'};
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  const fetch = vi.spyOn(globalThis, 'fetch');
  try {
    const api = projectMemory(server, scope);
    await expect(api.semanticStatus()).rejects.toMatchObject({code:'memory_scope_changed'});
    expect(fetch).not.toHaveBeenCalled();
    fetch.mockResolvedValueOnce(Response.json({notes:[], paused:false, scope_id:'projeto', semantic}));
    await api.search('');
    fetch.mockResolvedValueOnce(Response.json({scope_id:'outro', semantic}));
    await expect(api.semanticStatus()).rejects.toMatchObject({code:'memory_scope_changed'});
    expect(JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body))).toEqual({
      ...scope, action:'semantic_status', scope_id:'projeto',
    });
  } finally {
    fetch.mockRestore();
    _resetApiEnvForTests();
  }
});

it('só envia o consentimento de busca explícita com texto e significado ativado', async () => {
  const server = { id:'demo', baseUrl:'https://memory.test', label:'Teste', token:'owner' };
  const identity = { session:'privada', lifecycle_id:'vida' };
  const semantic = {enabled:true, available:true, state:'ready' as const, indexed:2, total:2, profile:'qwen', consent_id:'atual'};
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  const fetch = vi.spyOn(globalThis, 'fetch');
  try {
    const api = projectMemory(server, identity);
    const search = async (query:string, status?:typeof semantic) => {
      fetch.mockResolvedValueOnce(Response.json({scope_id:'projeto', notes:[], paused:false, semantic}));
      await api.search(query, status);
      return JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body));
    };
    expect(await search('')).not.toHaveProperty('query_consent');
    expect(await search('revisão', semantic)).toEqual({
      ...identity, scope_id:'projeto', query:'revisão', action:'search', limit:30, query_consent:'atual',
    });
    expect(await search('  ',semantic)).not.toHaveProperty('query_consent');
    expect(await search('revisão',{...semantic,enabled:false})).not.toHaveProperty('query_consent');
    expect(await search('revisão')).not.toHaveProperty('query_consent');
  } finally {
    fetch.mockRestore();
    _resetApiEnvForTests();
  }
});

it('indica texto local em falha transitória e diz que tenta sozinho na suspensão', () => {
  const status = {enabled:true, available:true, indexed:3, total:3, profile:'qwen', consent_id:'teste'};
  expect(memorySemanticDescription({...status, state:'unavailable'})).toBe(m.memory_beta_local());
  expect(memorySemanticDescription({...status, state:'suspended'})).toBe(m.memory_semantic_suspended());
});

it('nomeia os projetos com a busca pelo sentido falhando e a hora da nova tentativa', () => {
  const failing = ['a', 'b', 'c', 'd', 'e'];
  const overview = { state: 'ready' as const, indexed: 7, total: 9 };
  expect(memorySemanticFailing(overview)).toBeNull();
  expect(memorySemanticFailing({ ...overview, failing: failing.slice(0, 2) })).toBe(m.memory_semantic_failing({ projects: 'a, b' }));
  expect(memorySemanticFailing({ ...overview, failing })).toBe(
    m.memory_semantic_failing({ projects: m.memory_semantic_failing_more({ projects: 'a, b, c', n: 2 }) }));
  vi.useFakeTimers({ now: new Date('2030-01-02T03:00:00Z') });
  try {
    const one = { ...overview, failing: failing.slice(0, 1) };
    const time = new Date('2030-01-02T03:15:00Z').toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' });
    expect(memorySemanticFailing({ ...one, retry_at: '2030-01-02T03:15:00Z' })).toBe(m.memory_semantic_failing_at({ projects: 'a', time }));
    expect(memorySemanticFailing({ ...one, retry_at: '2030-01-02T02:59:00Z' })).toBe(m.memory_semantic_failing({ projects: 'a' }));
  } finally {
    vi.useRealTimers();
  }
});

it('diz quais notas não puderam ser lidas, e nada em servidor antigo', () => {
  const notes = ['notes/a', 'notes/b', 'notes/c', 'notes/d'].map((id) => ({ id, reason: 'no_header' }));
  expect(memoryUnreadable(undefined)).toBeNull();
  expect(memoryUnreadable([])).toBeNull();
  expect(memoryUnreadable(notes.slice(0, 1))).toBe(m.memory_unreadable_one({ notes: 'notes/a' }));
  expect(memoryUnreadable(notes.slice(0, 2))).toBe(m.memory_unreadable_many({ n: 2, notes: 'notes/a, notes/b' }));
  expect(memoryUnreadable(notes)).toBe(m.memory_unreadable_many({ n: 4, notes: 'notes/a, notes/b, notes/c…' }));
});

it('diz os arquivos do Claude que ficaram de fora, com o motivo, até cinco', () => {
  const skipped = (n: number, reason = 'too_large') => Array.from({ length: n }, (_, i) => ({ source: '.claude/x', file: `${i}.md`, reason }));
  expect(memoryClaudeSkipped([{ project_label: 'hangar' }])).toBe('');
  expect(memoryClaudeSkipped([{ project_label: 'hangar', skipped_notes: skipped(1) }, { project_label: 'web', skipped_notes: skipped(1, 'novo') }]))
    .toBe(m.memory_claude_skipped({ files: `.claude/x/0.md (${m.memory_claude_skipped_too_large()}), .claude/x/0.md (novo)` }));
  const files = [0, 1, 2, 3, 4].map((i) => `.claude/x/${i}.md (${m.memory_claude_skipped_too_large()})`).join(', ');
  expect(memoryClaudeSkipped([{ project_label: 'hangar', skipped_notes: skipped(7) }]))
    .toBe(m.memory_claude_skipped({ files: m.memory_claude_skipped_more({ files, n: 2 }) }));
});

it('separa por conta o arquivo de mesmo nome; o rótulo do projeto só vale sem a origem', () => {
  expect(memoryClaudeSkipped([{ project_label: 'hangar', skipped_notes: [
    { source: '.claude/x', file: 'a.md', reason: 'io' },
    { source: '.claude-2/x', file: 'a.md', reason: 'io' },
    { source: '', file: 'Regra', reason: 'destination_unreadable' },
  ] }])).toBe(m.memory_claude_skipped({ files: [`.claude/x/a.md (${m.memory_claude_skipped_io()})`, `.claude-2/x/a.md (${m.memory_claude_skipped_io()})`,
    `hangar/Regra (${m.memory_claude_skipped_destination_unreadable()})`].join(', ') }));
});

it('diz qual versão de outra máquina não entrou e por quê, e nada em servidor antigo', () => {
  expect(memoryRefused(undefined)).toBeNull();
  expect(memoryRefused([{ id: 'notes/a', reason: 'bad_content' }])).toBe(m.memory_refused_one({ notes: `notes/a (${m.memory_refused_bad_content()})` }));
  const line = memoryRefused([{ id: 'notes/a', reason: 'not_a_file' }, { id: 'notes/b', reason: 'motivo_novo' }]);
  expect(line).toBe(m.memory_refused_many({ n: 2, notes: `notes/a (${m.memory_refused_folder()}), notes/b (${m.memory_refused_other()})` }));
});

it('pede o estado da sincronização só no projeto aberto pela busca', async () => {
  const server = {id:'maquina', baseUrl:'https://memory.test', label:'Teste', token:'owner'};
  const scope = {session:'teste', lifecycle_id:'vida'};
  const api = projectMemory(server,scope);
  const status: MemorySync = {
    machine:'origem', peers:['destino'], notes:5, head:8, hosting:false,
    links:[{peer:'destino', card:'cartão daqui', approved:true, relay:null,
      confirmed:8, pending:0, deposited:0, received:3, problem:null}],
  };
  _resetApiEnvForTests();
  configureApi({getBaseUrl:() => '', getToken:() => null, onUnauthorized() {}, origin:null, createEventSource:vi.fn()});
  const fetch = vi.spyOn(globalThis,'fetch');
  try {
    await expect(api.sync({op:'status'})).rejects.toMatchObject({code:'memory_scope_changed'});
    expect(fetch).not.toHaveBeenCalled();
    fetch.mockResolvedValueOnce(Response.json({scope_id:'local', notes:[], paused:false, sync_supported:true}));
    await api.search('');
    fetch.mockResolvedValueOnce(Response.json({...status, scope_id:'local'}));
    expect((await api.sync({op:'status'})).links[0]?.approved).toBe(true);
    const retry = {op:'retry', peer:'destino', local_card:'cartão daqui'} as const;
    fetch.mockResolvedValueOnce(Response.json({...status, scope_id:'outro'}));
    await expect(api.sync(retry)).rejects.toMatchObject({code:'memory_scope_changed'});
    expect(JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body))).toEqual({
      ...scope, scope_id:'local', action:'sync', command:retry,
    });
  } finally {
    fetch.mockRestore();
    _resetApiEnvForTests();
  }
});

it('mostra bloqueios reais durante a reconexão automática', () => {
  expect(syncProblem('relay')).toBeUndefined();
  expect(syncProblem('offline')).toBeUndefined();
  expect(syncProblem('gap')).toBeUndefined();
  expect(syncProblem('key')).toBe(m.memory_sync_key());
  expect(syncProblem('storage')).toBe(m.memory_sync_storage());
  expect(syncProblem('refused')).toBe(m.memory_sync_refused());
  expect(syncProblem('approval')).toBe(m.memory_sync_approval());
  expect(syncProblem('offline','capture')).toBe(m.memory_sync_capture());
  expect(syncProblem(null,'peer')).toBe(m.memory_sync_peer());
  expect(syncProblem(null)).toBeUndefined();
});

it('a página do dono fala com as rotas por lugar, sem sessão e com os campos do servidor', async () => {
  const server = { id: 'demo', baseUrl: 'https://memory.test', label: 'Teste', token: 'owner' };
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  const fetch = vi.spyOn(globalThis, 'fetch');
  const sent = () => {
    const [url, init] = fetch.mock.calls.at(-1)!;
    return { url, method: init?.method ?? 'GET', body: init?.body ? JSON.parse(String(init.body)) : undefined };
  };
  const note = { id: 'pessoal:a', revision: 4, title: 'A', body: 'x', kind: 'note' as const, pinned: false,
    validity: 'current' as const, updated_at: '2026-12-10T12:00:00Z' };
  try {
    fetch.mockResolvedValueOnce(Response.json({ layers: [], team: { drafts: 0 }, projects: [], storage_dir: '/m', team_supported: true, sync_supported: true }));
    await memoryPlaces(server);
    expect(sent()).toEqual({ url: 'https://memory.test/api/memory/places', method: 'GET', body: undefined });
    fetch.mockResolvedValueOnce(Response.json({}));
    await memoryStats(server);
    expect(sent().url).toBe('https://memory.test/api/memory/stats?days=7');
    fetch.mockResolvedValueOnce(Response.json({ items: [] }));
    await memoryActivity(server, 5);
    expect(sent().url).toBe('https://memory.test/api/memory/activity?limit=5');

    const place = memoryPlace(server, 'pessoal');
    fetch.mockResolvedValueOnce(Response.json({ notes: [], total: 0, search_mode: 'text' }));
    await place.list({ sort: 'used', offset: 30, limit: 30 });
    expect(sent()).toEqual({ url: 'https://memory.test/api/memory/place', method: 'POST',
      body: { place: 'pessoal', action: 'list', sort: 'used', offset: 30, limit: 30 } });
    fetch.mockResolvedValueOnce(Response.json({ note }));
    await place.pin(note, true);
    expect(sent().body).toEqual({ place: 'pessoal', action: 'pin', id: 'pessoal:a', pinned: true, expected_revision: 4 });
    fetch.mockResolvedValueOnce(Response.json({ deleted: true }));
    await place.forget(note);
    expect(sent().body).toEqual({ place: 'pessoal', action: 'forget', id: 'pessoal:a', expected_revision: 4, confirm: true });
    // Nota nova no Conhecimento leva o tema junto da nota.
    fetch.mockResolvedValueOnce(Response.json({ note: { ...note, id: 'conhecimento:rust/x' } }));
    await memoryPlace(server, 'conhecimento').save(memoryCorrection(null, 'X', 'y'), 'rust');
    expect(sent().body).toEqual({ place: 'conhecimento', action: 'save', note: { title: 'X', body: 'y', topic: 'rust' } });
    fetch.mockResolvedValueOnce(Response.json({ note }));
    await place.save(memoryCorrection(note, 'A', 'z'));
    expect(sent().body.note).not.toHaveProperty('topic');
    fetch.mockResolvedValueOnce(Response.json({ batch: 'b', imported: 1 }));
    await memoryPlace(server, 'conhecimento').import({ markdown: '# A', topic: 'rust' }, 'd', ['x']);
    expect(sent().body).toEqual({ place: 'conhecimento', action: 'import', markdown: '# A', topic: 'rust', digest: 'd', selected: ['x'] });

    expect(place).not.toHaveProperty('share');
    expect(place).not.toHaveProperty('pause');
    const project = memoryPlace(server, projectPlace('f'.repeat(64)));
    fetch.mockResolvedValueOnce(Response.json({ paused: true }));
    await project.pause(true);
    expect(sent().body).toEqual({ place: `projeto:${'f'.repeat(64)}`, action: 'pause', paused: true });
    fetch.mockResolvedValueOnce(Response.json({ code: 'memory_team_draft_exists', detail: { code: 'memory_team_draft_exists' } }, { status: 409 }));
    const refused = await project.share('decisions/x').catch((e: unknown) => e);
    expect(teamDraftExists(refused)).toBe(true);
    expect(sent().body).toEqual({ place: `projeto:${'f'.repeat(64)}`, action: 'share', id: 'decisions/x', replace: false });
    expect(teamDraftExists(new Error('outro'))).toBe(false);
    expect(teamDraftExists(null)).toBe(false);
  } finally {
    fetch.mockRestore();
    _resetApiEnvForTests();
  }
});

it('a exportação recusada nomeia a nota na frase do app', async () => {
  const server = { id: 'demo', baseUrl: 'https://memory.test', label: 'Teste', token: 'owner' };
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  const detail = { code: 'memory_note_unreadable', params: { note: 'notes/fila' }, msg: 'texto-do-servidor' };
  const fetch = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(Response.json({ code: detail.code, detail }, { status: 409 }));
  try {
    const refused = await memoryPlace(server, 'pessoal').export().catch((e: unknown) => e);
    expect(errorText(refused)).toBe(m.memory_note_unreadable({ note: 'notes/fila' }));
    expect(errorText(refused)).toContain('notes/fila');
  } finally {
    fetch.mockRestore();
    _resetApiEnvForTests();
  }
});

it('dá nome ao lugar: camadas pela frase e projeto pelo rótulo da lista', () => {
  const projects = [{ id: 'a'.repeat(64), label: 'hangar' }];
  expect(memoryPlaceName('pessoal')).toBe(m.memory_page_place_personal());
  expect(memoryPlaceName('conhecimento')).toBe(m.memory_page_place_knowledge());
  expect(memoryPlaceName(projectPlace('a'.repeat(64)), projects)).toBe('hangar');
  expect(memoryPlaceName(projectPlace('b'.repeat(64)), projects)).toBe(m.memory_page_place_unknown());
});

it('conta as leituras com o dia e o agente da última, sem inventar agente', () => {
  const now = new Date(2026, 11, 16, 15, 0);
  const at = (day: number, hour = 9) => new Date(2026, 11, day, hour).getTime() / 1000;
  expect(memoryUsesText({ reads: 0, last_at: null, last_provider: null }, now)).toBe(m.memory_page_reads_none());
  expect(memoryUsesText({ reads: 3, last_at: at(16), last_provider: 'claude' }, now))
    .toBe(m.memory_page_reads_last_by({ reads: m.memory_page_reads_many({ n: 3 }), when: m.memory_page_today(), agent: 'Claude' }));
  expect(memoryUsesText({ reads: 1, last_at: at(15, 23), last_provider: 'codex' }, now))
    .toBe(m.memory_page_reads_last_by({ reads: m.memory_page_reads_one(), when: m.memory_page_yesterday(), agent: 'Codex' }));
  // Provider que o app não conhece sai como veio, não como "Claude".
  expect(memoryUsesText({ reads: 2, last_at: at(12), last_provider: 'novo' }, now))
    .toBe(m.memory_page_reads_last_by({ reads: m.memory_page_reads_many({ n: 2 }), when: m.memory_page_days_ago({ n: 4 }), agent: 'novo' }));
  expect(memoryUsesText({ reads: 2, last_at: at(12), last_provider: null }, now))
    .toBe(m.memory_page_reads_last({ reads: m.memory_page_reads_many({ n: 2 }), when: m.memory_page_days_ago({ n: 4 }) }));
  expect(memoryDayText(at(1), now)).toBe(new Date(2026, 11, 1, 9).toLocaleDateString(intlLocale()));
});

it('a página lê a busca geral, os vínculos de equipe e o gasto por dia, e importa do Claude Code', async () => {
  const server = { id: 'demo', baseUrl: 'https://memory.test', label: 'Teste', token: 'owner' };
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  const fetch = vi.spyOn(globalThis, 'fetch');
  const timeout = vi.spyOn(AbortSignal, 'timeout');
  const sent = () => {
    const [url, init] = fetch.mock.calls.at(-1)!;
    return { url, method: init?.method ?? 'GET', body: init?.body ? JSON.parse(String(init.body)) : undefined };
  };
  try {
    const places: MemoryPlaces = { layers: [], projects: [], storage_dir: '/m', team_supported: true, sync_supported: true,
      team: { drafts: 1, orgs: [{ org: 'acme', org_name: 'Acme', name: 'wiki' }] },
      semantic: { state: 'indexing', indexed: 3, total: 10 } };
    fetch.mockResolvedValueOnce(Response.json(places));
    expect(await memoryPlaces(server)).toEqual(places);
    const stats: MemoryStats = { notes: { total: 0, new_week: 0, daily: [] }, uses: { search: 0, read: 0, empty: 0, daily: [] },
      dreams: null, month: { key_usd: 0.6, account_usd: 0, cap_known: true, daily: [0, 0, 0, 0, 0, 0.1, 0.5] } };
    fetch.mockResolvedValueOnce(Response.json(stats));
    expect((await memoryStats(server)).month?.daily).toEqual([0, 0, 0, 0, 0, 0.1, 0.5]);

    const groups = [{ project_id: 'p', project_label: 'app', total_notes: 2, existing_notes: 0, sources: [{
      source_id: '.claude/-home-u-app', account: '.claude', folder: '-home-u-app', label: 'app', project_label: 'app',
      resolved_cwd: '/home/u/app', note_count: 2, matches_current: true }] }];
    fetch.mockResolvedValueOnce(Response.json({ groups }));
    expect(await memoryClaudeSources(server)).toEqual({ groups });
    expect(sent()).toEqual({ url: 'https://memory.test/api/memory/claude/sources', method: 'GET', body: undefined });

    const report = { imported_notes: 2, projects: [{ project_id: 'p', project_label: 'app', imported: 2, skipped: 0, batch: 'b' }] };
    fetch.mockResolvedValueOnce(Response.json(report));
    expect(await memoryClaudeImport(server, ['.claude/-home-u-app'])).toEqual(report);
    expect(sent()).toEqual({ url: 'https://memory.test/api/memory/claude/import', method: 'POST', body: { sources: ['.claude/-home-u-app'] } });
    // Muitas pastas levam mais que o prazo padrão das rotas.
    expect(timeout).toHaveBeenLastCalledWith(120_000);
    fetch.mockResolvedValueOnce(Response.json({ imported_notes: 0, projects: [], missing_sources: ['x'] }));
    await memoryClaudeImport(server);
    expect(sent().body).toEqual({ all: true });
  } finally {
    fetch.mockRestore();
    timeout.mockRestore();
    _resetApiEnvForTests();
  }
});

it('de onde veio a nota: conversa, importação, texto livre e nada', () => {
  expect(memoryEvidenceText(JSON.stringify({ provider: 'codex', conversation: 'hangar-x', first: 'a', last: 'b', sources: [] })))
    .toBe(m.mobile_memory_from_conversation({ agent: 'Codex', conversation: 'hangar-x' }));
  expect(memoryEvidenceText('Importação 20261216')).toBe(m.mobile_memory_from_import({ batch: '20261216' }));
  expect(memoryEvidenceText('AGENTS.md')).toBe('AGENTS.md');
  expect(memoryEvidenceText('{torto')).toBe('{torto');
  expect(memoryEvidenceText(null)).toBe(m.mobile_memory_from_owner());
});

it('linha da atividade: a consulta diz o que buscou e quanto achou', () => {
  const quoted = (text: string) => m.mobile_memory_act_quoted({ text });
  expect(memoryActivityLine({ at: 1, kind: 'agent_search', provider: 'codex', title: 'token de pareamento', hits: 2 })).toEqual({
    lead: m.mobile_memory_act_searched({ agent: 'Codex' }), sep: ' ',
    rest: `${quoted('token de pareamento')} · ${m.mobile_memory_act_found({ n: 2 })}`,
  });
  expect(memoryActivityLine({ at: 1, kind: 'agent_search', provider: 'claude', title: 'x', hits: 0 }).rest)
    .toBe(`${quoted('x')} · ${m.mobile_memory_act_found_none()}`);
  // Agente desconhecido aparece pelo nome cru, não como Claude.
  expect(memoryActivityLine({ at: 1, kind: 'agent_save', provider: 'novo-agente', title: 'Nota' }).lead)
    .toBe(m.mobile_memory_act_saved({ agent: 'novo-agente' }));
  expect(memoryActivityLine({ at: 1, kind: 'owner_taught', title: 'Nota' }))
    .toEqual({ lead: m.mobile_memory_act_owner_taught(), sep: ' ', rest: quoted('Nota') });
});

it('linha da atividade: a rodada do sonho traz o projeto e o que mudou, quando o servidor manda', () => {
  const dream = { at: 1, kind: 'dream' as const, project_label: 'hangar', run_id: 'r1' };
  expect(memoryActivityLine({ ...dream, projects: 1, cost_usd: 0.1, notes: { new: 3, changed: 5, removed: 0 } })).toEqual({
    lead: m.mobile_memory_act_dream(), sep: ' · ',
    rest: `hangar: ${m.dream_notes_new({ n: 3 })}, ${m.dream_notes_changed({ n: 5 })}`,
  });
  // Servidor de antes do resumo na atividade: só o projeto.
  expect(memoryActivityLine(dream).rest).toBe('hangar');
});

it('pasta da casa vira ~ em Linux, macOS e Windows', () => {
  expect(tildePath('/home/jefferson/pessoal/hangar')).toBe('~/pessoal/hangar');
  expect(tildePath('/Users/ana')).toBe('~');
  expect(tildePath('C:\\Users\\ana\\proj')).toBe('~\\proj');
  expect(tildePath('/srv/hangar')).toBe('/srv/hangar');
});
