import { expect, it, vi } from 'vitest';
import { _resetApiEnvForTests, configureApi } from './apiEnv';
import * as m from './paraglide/messages';
import { projectMemory } from './privateMemory';
import {
  draftReady, mayKeepRevision, memoryTeamOwner, publishedBinding, verifiedRevision, checkedTeamStatus, expireTeam, reviseDecision, teamCommand, teamDraft, teamFailure,
  type TeamDecision, type TeamRegistry, type TeamStatus,
} from './memoryTeam';

const binding = {org:'laboratorio', project:'equipe-a', name:'Projeto A', hosted:true, card:'public-card'};
const decision: TeamDecision = {
  id:'a', revision:3, sequence:9, title:'Texto', body:'Corpo', rationale:'Motivo', applies_to:'',
  can_revise:true, author:'ana', editor:'bia', updated_at:'2026-12-13T10:00:00Z',
};
const registry: TeamRegistry = {
  org:binding.org, project:binding.project, name:binding.name, account:'ana', role:'publisher', sequence:9,
  audience:[{account:'ana',role:'publisher'}], decisions:[decision], preview:{draft:reviseDecision(decision),token:'token'}, next_before:8,
};
const sample: TeamStatus = {online:true, binding, registry, members:['ana'], membership_tags:{ana:'antiga'}, organizations:[], draft:teamDraft()};

it('o rascunho originado de nota privada inclui somente o título e o corpo', () => {
  const note = {id:'private', title:'Texto',body:'Corpo', evidence:'fonte privada', links:['outra'], pinned:true};
  expect(teamDraft(note)).toEqual({id:null, expected_revision:0, title:'Texto',body:'Corpo', rationale:'',applies_to:''});
  expect(reviseDecision(decision)).toEqual({
    id:'a',expected_revision:3,title:'Texto',body:'Corpo',rationale:'Motivo',applies_to:'',
  });
});

it('revalida a permissão e a revisão da decisão antes de abrir a edição', () => {
  expect(verifiedRevision(registry,decision)).toEqual(reviseDecision(decision));
  expect(verifiedRevision({...registry, decisions:[{...decision,can_revise:false}]},decision)).toBeUndefined();
  expect(verifiedRevision(registry,{...decision,revision:2})).toBeUndefined();
  expect(verifiedRevision(null,decision)).toBeUndefined();
});

it('prende a confirmação de acesso à associação exibida, mesmo que a conta volte à empresa', () => {
  const command = teamCommand({op:'grant',account:'ana',role:'reader',membership_tag:sample.membership_tags.ana},binding);
  expect(command).toEqual({op:'grant',project:'equipe-a',account:'ana',role:'reader',membership_tag:'antiga'});
});

it('expirar o acesso conserva o rascunho privado e remove decisões, prévia e diretório', () => {
  const draft = {
    id:null, expected_revision:0, title:'Revisão privada', body:'Conferir as alterações antes de publicar.',
    rationale:'Evitar retrabalho.', applies_to:'Mudanças nas cobranças.',
  };
  const active = {...sample, binding:{...binding}, draft:{...draft}, organizations:[{slug:'laboratorio',name:'Laboratório'}]};
  const expired = {online:false, binding, draft, registry:null, members:[], membership_tags:{}, organizations:[]};
  const local = expireTeam(active);
  expect(local).toEqual(expired);
  expect(checkedTeamStatus({...active,online:false})).toEqual(expired);
  expect(teamCommand({op:'draft',draft:local.draft},local.binding)).toEqual({op:'draft',draft,project:'equipe-a'});
  expect(() => checkedTeamStatus({...sample,registry:{...registry,project:'equipe-b'}})).toThrow('memory_scope_changed');
  expect(teamCommand({op:'recover'},binding)).toEqual({op:'recover',project:binding.project});
  expect(teamCommand({op:'draft',draft:sample.draft},null)).toEqual({op:'draft',draft:sample.draft,project:null});
  expect(() => teamCommand({op:'withdraw',id:'a',expected_revision:3},null)).toThrow('memory_scope_changed');
});

it('confirma o texto com o recibo da prévia no mesmo projeto privado e coletivo', async () => {
  const server = {id:'origem', baseUrl:'https://memory.test', label:'Máquina', token:'owner'};
  const scope = {session:'teste', lifecycle_id:'vida'};
  const api = projectMemory(server,scope);
  _resetApiEnvForTests();
  configureApi({getBaseUrl:() => '', getToken:() => null, onUnauthorized() {}, origin:null, createEventSource:vi.fn()});
  const fetch = vi.spyOn(globalThis,'fetch');
  const timeout = vi.spyOn(AbortSignal,'timeout');
  try {
    await expect(api.team({op:'status'},null)).rejects.toMatchObject({code:'memory_scope_changed'});
    expect(fetch).not.toHaveBeenCalled();
    fetch.mockResolvedValueOnce(Response.json({scope_id:'local',notes:[],paused:false,team_supported:true}));
    await api.search('');
    expect(timeout).toHaveBeenCalledWith(8_000);
    expect(timeout).not.toHaveBeenCalledWith(90_000);
    timeout.mockClear();
    fetch.mockResolvedValueOnce(Response.json({...sample,scope_id:'local'}));
    const response = await api.team({op:'preview',draft:reviseDecision(decision)},binding);
    expect(timeout).toHaveBeenCalledWith(90_000);
    const preview = response.registry!.preview!;
    fetch.mockResolvedValueOnce(Response.json({...sample,scope_id:'outro'}));
    await expect(api.team({op:'publish',...preview},binding)).rejects.toMatchObject({code:'memory_scope_changed'});
    expect(JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body))).toEqual({
      ...scope,scope_id:'local',action:'team',command:{op:'publish',project:binding.project,token:'token',draft:preview.draft},
    });
  } finally {
    timeout.mockRestore();
    fetch.mockRestore();
    _resetApiEnvForTests();
  }
});

it('na renovação, restringe o texto em edição ao mesmo projeto, pessoa e revisão autorizada', () => {
  const draft = {...reviseDecision(decision),body:'Correção em andamento'};
  expect(mayKeepRevision(draft,registry,registry,false)).toBe(true);
  expect(mayKeepRevision(draft,registry,{...registry,project:'equipe-b'},false)).toBe(false);
  expect(mayKeepRevision(draft,registry,{...registry,account:'bia'},false)).toBe(false);
  expect(mayKeepRevision(draft,registry,{...registry,role:'reader'},false)).toBe(false);
  expect(mayKeepRevision(draft,registry,{...registry,decisions:[{...decision,can_revise:false}]},false)).toBe(false);
  expect(mayKeepRevision(draft,registry,{...registry,decisions:[{...decision,revision:4}]},false)).toBe(false);
  expect(mayKeepRevision(draft,registry,null,false)).toBe(false);
  const otherPage = {...registry,decisions:[],preview:{draft,token:'prévia'}};
  expect(mayKeepRevision(draft,registry,otherPage,false)).toBe(false);
  expect(mayKeepRevision(draft,registry,otherPage,true)).toBe(true);
});

it('o dono fala com a equipe pelo id do projeto, e sem ele pede as visões de todos', async () => {
  const server = { id: 'demo', baseUrl: 'https://memory.test', label: 'Teste', token: 'owner' };
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  const fetch = vi.spyOn(globalThis, 'fetch');
  const body = () => JSON.parse(String(fetch.mock.calls.at(-1)?.[1]?.body));
  const binding = { name: 'Time', org: 'acme', project: 'cartao', hosted: false, card: 'c' };
  const status = { online: true, organizations: [], members: [], membership_tags: {}, binding, draft: null, registry: null };
  try {
    fetch.mockResolvedValueOnce(Response.json(status));
    await memoryTeamOwner(server).run('local', { op: 'search', query: 'x' }, binding);
    expect(fetch.mock.calls.at(-1)?.[0]).toBe('https://memory.test/api/memory/team');
    // O projeto de fora é o id local; o de dentro do comando continua sendo o do cartão.
    expect(body()).toEqual({ project: 'local', command: { op: 'search', query: 'x', project: 'cartao' } });
    fetch.mockResolvedValueOnce(Response.json({ drafts: [], unreadable: [] }));
    await memoryTeamOwner(server).drafts();
    expect(body()).toEqual({ command: 'drafts' });
    fetch.mockResolvedValueOnce(Response.json({ items: [] }));
    await memoryTeamOwner(server).published('', { local: 7 });
    expect(body()).toEqual({ command: { op: 'published', query: '', before: { local: 7 } } });
    // Registro de outro vínculo na resposta: a tela recarrega em vez de mostrar decisão errada.
    fetch.mockResolvedValueOnce(Response.json({ ...status, registry: { project: 'outro', org: 'acme', name: 'Time' } }));
    await expect(memoryTeamOwner(server).run('local', { op: 'status' }, binding)).rejects.toMatchObject({ code: 'memory_scope_changed' });
  } finally {
    fetch.mockRestore();
    _resetApiEnvForTests();
  }
});

it('publicar exige título, decisão e justificativa', () => {
  expect(draftReady({ title: 'T', body: 'B', rationale: ' ' })).toBe(false);
  expect(draftReady({ title: 'T', body: 'B', rationale: 'R' })).toBe(true);
});

it('erro da equipe pelo código do servidor', () => {
  expect(teamFailure({ code: 'memory_invalid' })).toBe(m.memory_team_invalid());
  expect(teamFailure({ status: 409 })).toBe(m.memory_team_conflict());
  expect(teamFailure({ status: 403 })).toBe(m.memory_team_denied());
  expect(teamFailure(new Error('x'))).toBe(m.memory_team_failure());
});

it('retirar uma decisão publicada leva o cartão da consulta, só se ainda for a equipe da lista', () => {
  const item = {org:binding.org, name:binding.name};
  expect(publishedBinding(item, sample)).toBe(binding);
  expect(teamCommand({op:'withdraw',id:'a',expected_revision:3}, publishedBinding(item, sample)))
    .toEqual({op:'withdraw',id:'a',expected_revision:3,project:'equipe-a'});
  expect(publishedBinding({...item, name:'Outra'}, sample)).toBeNull();
  expect(publishedBinding({...item, org:'outra'}, sample)).toBeNull();
  expect(publishedBinding(item, {binding:null})).toBeNull();
});
