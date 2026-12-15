import { expect, it, vi } from 'vitest';
import { reviewMemoryCard, syncProblem, type MemorySync } from './memorySync';
import { memoryMetadata, memoryScope, memoryCorrection, memorySummaryChoices, sameSummaryMode, memorySettings, memorySemanticDescription, memorySemanticCost, projectMemory } from './privateMemory';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import * as m from './paraglide/messages';
import { intlLocale } from './i18n';

it('só o dono em sessão privada desta máquina pode abrir uma nota', () => {
  const machine = {id:'a'};
  const row = { serverId:'a', name:'p', lifecycle_id:'1' };
  expect(memoryScope(machine,row)).toEqual({session:'p',lifecycle_id:'1'});
  for(const other of [{serverId:'b'}, {shared:true}, {serverInvite:true}, {lifecycle_id:null}, {lifecycle_id:''}]) {
    expect(memoryScope(machine,{...row,...other})).toBeNull();
  }
  expect(memoryScope({...machine,invite:true}, row)).toBeNull();
});

it('corrigir preserva a revisão, evidência e classificação, sem copiar o índice', () => {
  const note = {id:'a',revision:3,title:'X',body:'antiga',pinned:true,kind:'decision' as const,validity:'current' as const,evidence:'fonte',links:['b'],backlinks:[],updated_at:'2026-12-10T12:00:00Z'};
  expect(memoryCorrection(note,'Y','nova')).toEqual({id:'a',expected_revision:3,title:'Y',body:'nova',pinned:true,kind:'decision',validity:'current',evidence:'fonte'});
});

it('só oferece API configurada e usa a conta do catálogo mesmo com apelido', () => {
  const claude=[{label:'Teste',path:'C:\\projetos\\.claude-trabalho'}, {label:'Padrão',path:'/local/.claude'}];
  expect(memorySummaryChoices({api_available:false},claude,[{id:'default'}]).map(c=>c.mode)).toEqual([
    'manual','session',{account:{provider:'claude',account:'trabalho'}},{account:{provider:'codex',account:'default'}},
  ]);
  expect(memorySummaryChoices({api_available:true},[],[]).map(c=>c.mode)).not.toContain('api');
  const destination = {api_available:true, api_id:'destino', api_label:'api.example · modelo'};
  const option = memorySummaryChoices(destination,[],[]).find(c=>c.mode==='api');
  expect(option?.label).toContain(destination.api_label);
  expect(option?.api_id).toBe('destino');
});

it('oferece os modos novos só quando o servidor os anuncia e distingue harness de conta', () => {
  const harness = {harness:{provider:'claude' as const}};
  const account = {account:{provider:'claude' as const, account:'trabalho'}};
  const modes = memorySummaryChoices({dream_api_available:true, openrouter_available:true,
    claude_harness_available:true, codex_harness_available:false},[],[]).map(c=>c.mode);
  expect(modes).toEqual(['manual','session','dream_api','openrouter',harness]);
  expect(memorySummaryChoices({},[],[]).map(c=>c.mode)).toEqual(['manual','session']);
  expect(sameSummaryMode(harness,{harness:{provider:'claude'}})).toBe(true);
  expect(sameSummaryMode(harness,account)).toBe(false);
  expect(sameSummaryMode(account,harness)).toBe(false);
  expect(sameSummaryMode(account,{account:{provider:'claude', account:'trabalho'}})).toBe(true);
  expect(sameSummaryMode('dream_api','openrouter')).toBe(false);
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

it('distingue ausência de chave de custo zero e arredonda a estimativa para cima', () => {
  const status = {enabled:false, available:false, state:'off' as const, indexed:0, total:0,
    estimated_usd:0, cost_per_million_usd:0.02, profile:'qwen', consent_id:'aceite'};
  expect(memorySemanticDescription(status)).toBe(m.memory_semantic_no_key());
  expect(memorySemanticCost(status)).toBe(m.memory_semantic_rate({ rate: (0.02).toLocaleString(intlLocale()) }));
  expect(memorySemanticCost({...status, available:true, total:1, estimated_usd:0.00000021})).toMatch(/0[,.]000001/);
});

it('limita a autorização de busca ao projeto e consulta o progresso sem repetir a busca', async () => {
  const server = { id: 'demo', baseUrl: 'https://memory.test', label: 'Teste', token: 'owner' };
  const scope = { session:'agente', lifecycle_id:'vida' };
  const semantic = {enabled:false, available:true, state:'off', indexed:0, total:2,
    estimated_usd:0.0001, cost_per_million_usd:0.02, profile:'qwen', consent_id:'aceite'};
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  const fetch = vi.spyOn(globalThis, 'fetch');
  try {
    const api = projectMemory(server, scope);
    await expect(api.semantic(true, semantic)).rejects.toMatchObject({code:'memory_scope_changed'});
    expect(fetch).not.toHaveBeenCalled();
    fetch.mockResolvedValueOnce(Response.json({notes:[], paused:false, scope_id:'projeto', semantic}));
    const result = await api.search('');
    fetch.mockResolvedValueOnce(Response.json({scope_id:'projeto', semantic:{...semantic,enabled:true,state:'indexing'}}));
    const changed = await api.semantic(true, result.semantic!);
    expect(changed.semantic.state).toBe('indexing');
    expect(JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body))).toEqual({
      ...scope, action:'semantic', scope_id:'projeto', enabled:true, consent_id:'aceite',
    });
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
  const semantic = {enabled:true, available:true, state:'ready' as const, indexed:2, total:2,
    estimated_usd:0, cost_per_million_usd:0.02, profile:'qwen', consent_id:'atual'};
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

it('indica texto local em falha transitória e orienta reautorização na suspensão', () => {
  const status = {enabled:true, available:true, indexed:3, total:3,
    estimated_usd:0, cost_per_million_usd:0.02, profile:'qwen', consent_id:'teste'};
  expect(memorySemanticDescription({...status, state:'unavailable'})).toBe(m.memory_beta_local());
  expect(memorySemanticDescription({...status, state:'suspended'})).toBe(m.memory_semantic_suspended());
});

it('só inclui o primeiro pedido com suporte e autorização explícita na própria ativação', async () => {
  const server = { id:'demo', baseUrl:'https://memory.test', label:'Teste', token:'owner' };
  const identity = { session:'privada', lifecycle_id:'vida' };
  const legacy = { consent_id:'aceite' };
  const status = { ...legacy, first_prompt_supported:true };
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  const fetch = vi.spyOn(globalThis, 'fetch');
  try {
    const api = projectMemory(server, identity);
    fetch.mockResolvedValueOnce(Response.json({scope_id:'projeto', notes:[], paused:false}));
    await api.search('');
    const configure = async (enabled:boolean, consent:typeof legacy, checked?:boolean) => {
      fetch.mockResolvedValueOnce(Response.json({scope_id:'projeto', semantic:{enabled}}));
      await api.semantic(enabled, consent, checked);
      return JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body));
    };
    const grant = {...identity, scope_id:'projeto', action:'semantic', enabled:true, consent_id:'aceite'};
    expect(await configure(true, status, true)).toEqual({...grant, first_prompt:true});
    expect(await configure(true, status)).toEqual(grant);
    expect(await configure(true, legacy, true)).toEqual(grant);
    expect(await configure(false, status, true)).toEqual({...grant, enabled:false});
  } finally {
    fetch.mockRestore();
    _resetApiEnvForTests();
  }
});

it('vincula a aprovação ao cartão conferido e ao projeto aberto pela busca', async () => {
  const server = {id:'maquina', baseUrl:'https://memory.test', label:'Teste', token:'owner'};
  const scope = {session:'teste', lifecycle_id:'vida'};
  const api = projectMemory(server,scope);
  const offer = {op:'inspect', peer:'destino', card:'cartão de lá'} as const;
  const status: MemorySync = {
    machine:'origem', peers:['destino'], notes:5, head:8, hosting:false, conflicts:[],
    links:[{peer:'destino', card:'cartão daqui', fingerprint:'ab', approved:false, paused:false, relay:null,
      confirmed:0, pending:8, deposited:0, received:0, problem:null}],
    preview:{ machine:'destino', scope:'projeto-remoto', fingerprint:'cd' },
  };
  _resetApiEnvForTests();
  configureApi({getBaseUrl:() => '', getToken:() => null, onUnauthorized() {}, origin:null, createEventSource:vi.fn()});
  const fetch = vi.spyOn(globalThis,'fetch');
  try {
    await expect(api.sync(offer)).rejects.toMatchObject({code:'memory_scope_changed'});
    expect(fetch).not.toHaveBeenCalled();
    fetch.mockResolvedValueOnce(Response.json({scope_id:'local', notes:[], paused:false, sync_supported:true}));
    await api.search('');
    fetch.mockResolvedValueOnce(Response.json({...status, scope_id:'local'}));
    const review = reviewMemoryCard(await api.sync(offer),offer);
    expect(review.description).toContain('cd');
    expect(review.description).not.toContain(offer.card);
    fetch.mockResolvedValueOnce(Response.json({...status, scope_id:'outro'}));
    await expect(api.sync(review.command)).rejects.toMatchObject({code:'memory_scope_changed'});
    expect(JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body))).toEqual({
      ...scope, scope_id:'local', action:'sync',
      command:{op:'approve', peer:'destino', card:'cartão de lá', local_card:'cartão daqui'},
    });
    expect(() => reviewMemoryCard({...status,preview:null},offer)).toThrow('memory_invalid');
    expect(() => reviewMemoryCard({...status,preview:{...status.preview!,machine:'terceira'}},offer)).toThrow('memory_invalid');
    expect(() => reviewMemoryCard({...status,links:[]},offer)).toThrow('memory_invalid');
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
  expect(syncProblem('offline','capture')).toBe(m.memory_sync_capture());
  expect(syncProblem(null,'peer')).toBe(m.memory_sync_peer());
  expect(syncProblem(null)).toBeUndefined();
});

it('distingue versões com conteúdo igual e fixação, origem ou instante diferentes', () => {
  const choice = {title:'Igual', body:'Igual', kind:'decision' as const, pinned:false, validity:'current' as const,
    hash:'abcdef12', updated_at:'2026-12-12T00:30:00Z', evidence:'anotação'};
  const label = memoryMetadata(choice);
  expect(label).toContain('anotação');
  expect(label).toContain(choice.updated_at);
  expect(label).toContain(choice.hash);
  expect(label).not.toContain(m.memory_beta_star());
  expect(memoryMetadata({...choice,pinned:true})).toContain(m.memory_beta_star());
  expect(memoryMetadata({...choice,kind:'inbox'})).toContain(m.memory_beta_inbox());
});
