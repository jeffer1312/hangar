import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import {
  claudeAccountFolder,
  abbrevNum, attentionFeed, countAwaiting, effectiveGroupBy, fmtWhen, formatElapsed, groupSelectedByServer, initials, nextAwaiting,
  pedeMarcacao,
  projectKey, projectLabel, encodeCompareIds, parseCompareIds, latestAssistantEvent, resetsIn, relativeTime,
  clusterByPair, railLabel, sessionHeaderDescription, sortSessions, bubblesFromTail, ctxWindow, fileKind, fmtBytes, providerName, providerTag, isOrq,
  untrackedReason,
  summarizeText, summarizeToolInput, summarizeToolResult, toolPhase, toolGroupLabel, toolGroupCounts, toolGroupTitulo, splitTerminalRun, terminalFoldKind, terminalFoldTitle, toolVerbo, familiaTool,
  rotuloEstado, shownState, waitsForUser,
  splitTodoBlock, parseImageMessage, parseCanal, parseRealtimeDelegation, parsePeerMessage, basename,
  parseFilePaths, hideAttachmentPaths, codeCitation, separarComando, nomeFerramenta, terminalFileTool, terminalToolName,
} from './format';
import type { ChatEvent, State } from './types';
import { overwriteGetLocale } from './paraglide/runtime';
import * as m from './paraglide/messages';
import { intlLocale } from './i18n';
import contextRefsFixtures from './contextRefs.fixtures.json';

// Default dos testes antigos: eles foram escritos esperando pt-BR. Quem troca de idioma seta
// o locale DENTRO do teste e o beforeEach repoe o pt a cada it — nenhum estado vaza entre tests.
beforeEach(() => overwriteGetLocale(() => 'pt'));

it('identifica origem de voz sem confundir com par nem perder o contexto', () => {
  const raw = '<realtime_delegation>\n  <input>Essa sessão, cê consegue ver?</input>\n'
    + '  <transcript_delta>user: Essas...\nassistant: Vou conferir.</transcript_delta>\n</realtime_delegation>';
  expect(parseRealtimeDelegation(raw)).toEqual({ input: 'Essa sessão, cê consegue ver?', transcript: 'user: Essas...\nassistant: Vou conferir.' });
  expect(parsePeerMessage(raw)).toBeNull();
  expect(parseRealtimeDelegation('Explique ' + raw)).toBeNull();
  expect(parseRealtimeDelegation('```xml\n' + raw + '\n```')).toBeNull();
  expect(parseRealtimeDelegation('<realtime_delegation><input>incompleto')).toBeNull();
  expect(parseRealtimeDelegation('<realtime_delegation request_id="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"><input>Enviar completo</input></realtime_delegation>')?.input)
    .toBe('Enviar completo');
});

it('recado de par externo tem escopo próprio', () => {
  expect(parsePeerMessage('[de fora: pc-ana::api] faz o deploy')).toEqual({ from: 'pc-ana::api', text: 'faz o deploy', scope: 'external' });
  expect(parsePeerMessage('[de: api] oi')?.scope).toBe('peer');
});

it('mensagem de plugin do Claude Code vira aviso automático', () => {
  expect(parsePeerMessage('The acme plugin sent a message:\n[acme] Aviso automático do mod\n\nThis is how Claude Code surfaces a prompt a plugin submits between turns.'))
    .toEqual({ from: 'plugin acme', text: '[acme] Aviso automático do mod', scope: 'panel' });
});

describe('abbrevNum', () => {
  it('abbreviates millions', () => {
    expect(abbrevNum(3_668_662)).toBe('3.7M');
  });
  it('abbreviates billions', () => {
    expect(abbrevNum(1_539_946_914)).toBe('1.5B');
  });
  it('abbreviates thousands', () => {
    expect(abbrevNum(12_500)).toBe('12.5K');
  });
  it('leaves small numbers as-is', () => {
    expect(abbrevNum(999)).toBe('999');
  });
  it('drops trailing .0', () => {
    expect(abbrevNum(2_000_000)).toBe('2M');
  });
});

describe('initials', () => {
  it('sessões irmãs não colidem: o sufixo numérico entra na sigla', () => {
    expect(initials('claude-cockpit')).toBe('CC');
    expect(initials('claude-cockpit-2')).toBe('C2');
    expect(initials('hangar-logo')).toBe('HL');
    expect(initials('api-3')).toBe('A3');
    // dois dígitos ainda cabem; três não são sufixo de sessão irmã, é nome
    expect(initials('worker-12')).toBe('W12');
    // três+ palavras: a letra sai da palavra ANTES do número, senão a família inteira colide
    expect(initials('svc-mailer-2')).toBe('M2');
    expect(initials('svc-report-ai-2')).toBe('A2');
    expect(initials('jeffer1312')).toBe('JE');
  });

  it('família com número no meio e sufixo textual: a letra do sufixo distingue (task-4021-api → TA)', () => {
    expect(initials('task-4021-api')).toBe('TA');
    expect(initials('task-4021-front')).toBe('TF');
    expect(initials('task-4021-sync-b')).toBe('TS');
    expect(initials('task-4020-kimi')).toBe('TK');
    // sem número no meio, nada muda: o fallback de sempre continua valendo
    expect(initials('claude-cockpit-extra')).toBe('CC');
  });

  it('takes first letter of each of two words', () => {
    expect(initials('api-front')).toBe('AF');
  });
  it('splits on non-alphanumeric separators', () => {
    expect(initials('app_web')).toBe('AW');
    expect(initials('foo bar baz')).toBe('FB');
  });
  it('uses first two chars for a single word', () => {
    expect(initials('jeffer1312')).toBe('JE');
  });
  it('uppercases', () => {
    expect(initials('vps')).toBe('VP');
  });
  it('returns empty string for empty input', () => {
    expect(initials('')).toBe('');
    // nome só com separadores: não pode virar sigla vazia (o chip do trilho ficaria em branco)
    expect(initials('---')).toBe('--');
    expect(initials('___')).toBe('__');
  });
});

describe('opções em letras na resposta final', () => {
  it('esperam a pessoa como a pergunta aberta, sem mudar o estado de verdade', () => {
    const replied = { state: 'idle' as const, awaiting_reply: true };
    expect(waitsForUser(replied)).toBe(true);
    expect(shownState(replied)).toBe('awaiting_input');
    expect(replied.state).toBe('idle');
    expect(waitsForUser({ state: 'idle' as const })).toBe(false);
    expect(waitsForUser({ state: 'working' as const, awaiting_reply: true })).toBe(false);
    expect(shownState({ state: 'working' as const, awaiting_reply: true })).toBe('working');
    expect(waitsForUser({ state: 'working' as const, pending_questions: 1 })).toBe(true);
  });

  it('entram na contagem, na fila de atenção e no topo da lista', () => {
    const rows = [
      { name: 'b', state: 'idle' as const, awaiting_reply: true },
      { name: 'a', state: 'idle' as const },
      { name: 'c', state: 'awaiting_input' as const },
    ];
    expect(countAwaiting(rows)).toBe(2);
    expect(attentionFeed(rows).map((s) => s.name)).toEqual(['b', 'c']);
    expect(sortSessions(rows).map((s) => s.name)).toEqual(['b', 'c', 'a']);
    expect(nextAwaiting(rows, 'b')).toBe('c');
  });
});

describe('countAwaiting', () => {
  it('counts only awaiting_input sessions', () => {
    const sessions = [
      { state: 'awaiting_input' as const },
      { state: 'working' as const },
      { state: 'awaiting_input' as const },
      { state: 'idle' as const },
      { state: 'dead' as const },
    ];
    expect(countAwaiting(sessions)).toBe(2);
  });

  it('returns 0 for an empty list', () => {
    expect(countAwaiting([])).toBe(0);
  });

  it('returns 0 when none are awaiting', () => {
    expect(countAwaiting([{ state: 'working' as const }, { state: 'idle' as const }])).toBe(0);
  });

  it('counts a session with a pending question even while it still reads as working', () => {
    expect(countAwaiting([
      { state: 'working' as const, pending_questions: 1 },
      { state: 'working' as const, pending_questions: 0 },
      { state: 'idle' as const, pending_questions: null },
    ])).toBe(1);
  });
});

describe('nextAwaiting', () => {
  it('returns null when nothing is awaiting', () => {
    const sessions = [{ name: 'a', state: 'idle' as const }, { name: 'b', state: 'working' as const }];
    expect(nextAwaiting(sessions, 'a')).toBeNull();
  });

  it('jumps to the single awaiting session when current is not it', () => {
    const sessions = [
      { name: 'a', state: 'idle' as const },
      { name: 'b', state: 'awaiting_input' as const },
    ];
    expect(nextAwaiting(sessions, 'a')).toBe('b');
  });

  it('wraps around from the last awaiting session back to the first', () => {
    const sessions = [
      { name: 'a', state: 'awaiting_input' as const },
      { name: 'b', state: 'awaiting_input' as const },
      { name: 'c', state: 'awaiting_input' as const },
    ];
    expect(nextAwaiting(sessions, 'c')).toBe('a');
  });

  it('skips past the current session when it is itself awaiting', () => {
    const sessions = [
      { name: 'a', state: 'awaiting_input' as const },
      { name: 'b', state: 'awaiting_input' as const },
      { name: 'c', state: 'awaiting_input' as const },
    ];
    expect(nextAwaiting(sessions, 'a')).toBe('b');
  });

  it('returns itself when it is the only awaiting session', () => {
    const sessions = [{ name: 'a', state: 'awaiting_input' as const }];
    expect(nextAwaiting(sessions, 'a')).toBe('a');
  });
});

describe('pedeMarcacao', () => {
  it('reconhece o menu de marcação pela caixa na frente da opção', () => {
    // Caso vivo de 25/08/2026: a tira de atenção mostrou "[ ] backend" como resposta rápida.
    expect(pedeMarcacao(['[✓] app de desktop', '[ ] backend', '[ ] Type something'])).toBe(true);
  });

  it('basta UMA opção com caixa — o escape do AskUserQuestion vem sem ela', () => {
    expect(pedeMarcacao(['[ ] app de desktop', '[ ] backend', 'Chat about this'])).toBe(true);
  });

  it('escolha única não pede marcação', () => {
    expect(pedeMarcacao(['Gerar miniatura no backend', 'Remover exibição no front'])).toBe(false);
  });

  it('lista vazia ou ausente não pede marcação', () => {
    expect(pedeMarcacao([])).toBe(false);
    expect(pedeMarcacao(undefined)).toBe(false);
    expect(pedeMarcacao(null)).toBe(false);
  });

  it('colchete no MEIO do texto não conta — só o que abre a linha', () => {
    expect(pedeMarcacao(['Rodar com [--force]', 'Cancelar'])).toBe(false);
  });
});

describe('attentionFeed', () => {
  it('keeps only awaiting_input sessions', () => {
    const sessions = [
      { name: 'a', state: 'working' as const, last_activity: 1 },
      { name: 'b', state: 'awaiting_input' as const, last_activity: 2 },
      { name: 'c', state: 'idle' as const, last_activity: 3 },
      { name: 'd', state: 'awaiting_input' as const, last_activity: 4 },
    ];
    expect(attentionFeed(sessions).map((s) => s.name)).toEqual(['b', 'd']);
  });

  it('sorts oldest-waiting (smallest last_activity) first', () => {
    const sessions = [
      { name: 'newer', state: 'awaiting_input' as const, last_activity: 200 },
      { name: 'older', state: 'awaiting_input' as const, last_activity: 100 },
      { name: 'mid', state: 'awaiting_input' as const, last_activity: 150 },
    ];
    expect(attentionFeed(sessions).map((s) => s.name)).toEqual(['older', 'mid', 'newer']);
  });

  it('merges across servers (any shape with the fields) and puts missing last_activity last', () => {
    const sessions = [
      { name: 'z', state: 'awaiting_input' as const, last_activity: null, serverId: 's2' },
      { name: 'a', state: 'awaiting_input' as const, last_activity: 50, serverId: 's1' },
    ];
    expect(attentionFeed(sessions).map((s) => s.name)).toEqual(['a', 'z']);
  });

  it('breaks ties by name for a stable order', () => {
    const sessions = [
      { name: 'beta', state: 'awaiting_input' as const, last_activity: 10 },
      { name: 'alpha', state: 'awaiting_input' as const, last_activity: 10 },
    ];
    expect(attentionFeed(sessions).map((s) => s.name)).toEqual(['alpha', 'beta']);
  });

  it('returns an empty list when nothing is awaiting', () => {
    expect(attentionFeed([{ name: 'a', state: 'idle' as const }])).toEqual([]);
  });
});

describe('projectKey', () => {
  it('strips a trailing slash', () => {
    expect(projectKey('/home/user/repo/')).toBe('/home/user/repo');
  });
  it('keeps the root path as-is', () => {
    expect(projectKey('/')).toBe('/');
  });
  it('keeps a nested path as-is (no trailing slash)', () => {
    expect(projectKey('/home/user/repo/backend')).toBe('/home/user/repo/backend');
  });
  it('same cwd with/without trailing slash -> same key', () => {
    expect(projectKey('/a/b/c')).toBe(projectKey('/a/b/c/'));
  });
  it('falls back to a fixed sentinel when there is no cwd', () => {
    const noCwd = projectKey(undefined);
    expect(projectKey(null)).toBe(noCwd);
    expect(projectKey('')).toBe(noCwd);
    expect(noCwd).not.toBe(projectKey('/'));
  });
});

describe('groupSelectedByServer', () => {
  const sessions = [
    { name: 'a', serverId: 's1' },
    { name: 'b', serverId: 's1' },
    { name: 'c', serverId: 's2' },
    { name: 'd', serverId: 's2' },
  ];

  it('groups selected names by their owning server', () => {
    const selected = new Set(['s1:a', 's2:c', 's2:d']);
    const grouped = groupSelectedByServer(sessions, selected);
    expect(grouped.get('s1')).toEqual(['a']);
    expect(grouped.get('s2')).toEqual(['c', 'd']);
    expect(grouped.size).toBe(2);
  });

  it('omits servers with nothing selected', () => {
    const grouped = groupSelectedByServer(sessions, new Set(['s1:a']));
    expect(grouped.has('s2')).toBe(false);
  });

  it('returns an empty map when nothing is selected', () => {
    expect(groupSelectedByServer(sessions, new Set()).size).toBe(0);
  });

  it('ignores selection keys that do not match any session', () => {
    const grouped = groupSelectedByServer(sessions, new Set(['s1:a', 's3:ghost']));
    expect(grouped.size).toBe(1);
    expect(grouped.get('s1')).toEqual(['a']);
  });
});

describe('effectiveGroupBy', () => {
  it('keeps the preference when there are 2+ servers', () => {
    expect(effectiveGroupBy('server', 2)).toBe('server');
    expect(effectiveGroupBy('project', 3)).toBe('project');
  });
  it('falls back to a flat list when "server" has nothing to separate', () => {
    expect(effectiveGroupBy('server', 1)).toBe('none');
    expect(effectiveGroupBy('server', 0)).toBe('none');
  });
  it('never overrides "project" or "none" — both are valid with any server count', () => {
    expect(effectiveGroupBy('project', 1)).toBe('project');
    expect(effectiveGroupBy('none', 1)).toBe('none');
    expect(effectiveGroupBy('none', 3)).toBe('none');
  });
});

describe('claudeAccountFolder', () => {
  it('é o nome que o DELETE da conta resolve, nunca o apelido', () => {
    expect(claudeAccountFolder('/home/u/.claude-claude-200-5')).toBe('claude-200-5');
    expect(claudeAccountFolder('C:\\Users\\u\\.claude-work')).toBe('work');
  });
  it('a pasta padrão e o que não é conta ficam sem nome', () => {
    expect(claudeAccountFolder('/home/u/.claude')).toBeNull();
    expect(claudeAccountFolder('/home/u/.claude-')).toBeNull();
    expect(claudeAccountFolder(undefined)).toBeNull();
    expect(claudeAccountFolder(null)).toBeNull();
  });
});

describe('basename', () => {
  it('pega o último segmento de um caminho unix', () => {
    expect(basename('/home/user/repo')).toBe('repo');
    expect(basename('/home/user/repo/')).toBe('repo');
  });
  it('pega o último segmento de um caminho do WINDOWS', () => {
    // Sem isto o cwd voltava INTEIRO — a sessão criada pelo app nascia chamada
    // `C--Sistemas-DotNet-PssBackend` (o caminho todo, depois do sanitizador do nome).
    expect(basename('C:\\Sistemas\\DotNet\\PssBackend')).toBe('PssBackend');
    expect(basename('C:\\Sistemas\\DotNet\\PssBackend\\')).toBe('PssBackend');
    expect(basename('\\\\servidor\\share\\projeto')).toBe('projeto');
  });
  it('não quebra por contrabarra num caminho unix — lá ela é nome de arquivo válido', () => {
    expect(basename('/home/user/pasta\\estranha')).toBe('pasta\\estranha');
  });
});

describe('projectLabel', () => {
  it('is the basename for a trailing-slash path', () => {
    expect(projectLabel('/home/user/repo/')).toBe('repo');
  });
  it('is the root path itself when cwd is root', () => {
    expect(projectLabel('/')).toBe('/');
  });
  it('is the basename for a nested path', () => {
    expect(projectLabel('/home/user/repo/backend')).toBe('backend');
  });
  it('has a fixed label when there is no cwd', () => {
    expect(projectLabel(undefined)).toBe('sem projeto');
    expect(projectLabel(null)).toBe('sem projeto');
  });
});

describe('encodeCompareIds / parseCompareIds', () => {
  it('round-trips a normal list', () => {
    const ids = [{ serverId: 's1', name: 'work' }, { serverId: 's2', name: 'home' }];
    expect(parseCompareIds(encodeCompareIds(ids))).toEqual(ids);
  });

  it('escapes literal separators inside ids/names so they never collide with , or :', () => {
    const ids = [{ serverId: 'a:b', name: 'x,y' }, { serverId: 'c,d', name: 'e:f' }];
    const encoded = encodeCompareIds(ids);
    expect(encoded).not.toMatch(/a:b|x,y|c,d|e:f/); // valores crus não sobrevivem ao encode
    expect(parseCompareIds(encoded)).toEqual(ids);
  });

  it('parses an empty param as an empty list', () => {
    expect(parseCompareIds('')).toEqual([]);
  });

  it('drops malformed pairs (no colon, or missing side)', () => {
    expect(parseCompareIds('noColonHere')).toEqual([]);
    expect(parseCompareIds(':nome')).toEqual([]); // serverId vazio
    expect(parseCompareIds('srv:')).toEqual([]); // nome vazio
  });

  it('keeps well-formed pairs alongside malformed ones', () => {
    const encoded = `${encodeURIComponent('s1')}:${encodeURIComponent('a')},garbage,${encodeURIComponent('s2')}:${encodeURIComponent('b')}`;
    expect(parseCompareIds(encoded)).toEqual([{ serverId: 's1', name: 'a' }, { serverId: 's2', name: 'b' }]);
  });
});

describe('latestAssistantEvent', () => {
  const asst = (id: string, text: string): ChatEvent => ({ kind: 'assistant_msg', id, text });
  const userMsg = (id: string, text: string): ChatEvent => ({ kind: 'user_msg', id, text });

  it('returns the last assistant_msg with text', () => {
    const events = [asst('1', 'oi'), userMsg('2', 'e ai'), asst('3', 'tudo bem')];
    expect(latestAssistantEvent(events)?.id).toBe('3');
  });

  it('skips assistant_msg entries without text', () => {
    const events = [asst('1', 'primeira'), { kind: 'assistant_msg', id: '2' } as ChatEvent];
    expect(latestAssistantEvent(events)?.id).toBe('1');
  });

  it('returns null when there is no assistant_msg', () => {
    expect(latestAssistantEvent([userMsg('1', 'oi')])).toBeNull();
  });

  it('returns null for an empty list', () => {
    expect(latestAssistantEvent([])).toBeNull();
  });
});

describe('resetsIn', () => {
  const FIXED = Date.UTC(2026, 0, 1, 12);
  beforeEach(() => { vi.useFakeTimers(); vi.setSystemTime(FIXED); });
  afterEach(() => { vi.useRealTimers(); });
  const now = () => FIXED / 1000;
  it('formata instante FUTURO como "em X" (o bug era cair em "agora")', () => {
    expect(resetsIn(now() + 7 * 86400)).toBe('em 7 d');
    expect(resetsIn(now() + 2 * 3600)).toBe('em 2 h');
    expect(resetsIn(now() + 30 * 60)).toBe('em 30 min');
  });
  it('arredonda pra pelo menos 1 min e trata falsy/passado como vazio', () => {
    expect(resetsIn(now() + 20)).toBe('em 1 min');   // <1min -> não vira "em 0 min"
    expect(resetsIn(null)).toBe('');
    expect(resetsIn(now() - 3600)).toBe('');          // já passou -> vazio
  });
});

describe('fmtWhen', () => {
  it('returns empty string for falsy timestamps', () => {
    expect(fmtWhen(0)).toBe('');
    expect(fmtWhen(null)).toBe('');
    expect(fmtWhen(undefined)).toBe('');
  });

  it('formats epoch SECONDS (x1000) as a local short date-time', () => {
    const ts = 1_700_000_000; // epoch em segundos
    // fmtWhen usa o locale ESCOLHIDO no app (intlLocale), nao o do navegador (array vazio).
    const expected = new Date(ts * 1000).toLocaleString(intlLocale(), { dateStyle: 'short', timeStyle: 'short' });
    expect(fmtWhen(ts)).toBe(expected);
    expect(fmtWhen(ts)).not.toBe('');
  });

  it('fmtWhen segue o idioma: em ingles sai no formato en-US, nao no do SO', () => {
    // Regressao real pega por este caso: a fonte ficou em toLocaleString([], ...) (locale do SO)
    // enquanto o teste comparava com intlLocale() — em maquina pt-BR os dois coincidiam e o teste
    // passava verde por acidente; com LC_ALL=C (ou qualquer SO en) ele fechava em vermelho.
    const ts = 1_700_000_000;
    overwriteGetLocale(() => 'en');
    expect(fmtWhen(ts)).toBe(new Date(ts * 1000).toLocaleString('en-US', { dateStyle: 'short', timeStyle: 'short' }));
    overwriteGetLocale(() => 'pt');
    expect(fmtWhen(ts)).toBe(new Date(ts * 1000).toLocaleString('pt-BR', { dateStyle: 'short', timeStyle: 'short' }));
  });
});

describe('sessionHeaderDescription', () => {
  it('a descrição vence a tarefa do grupo', () => {
    expect(sessionHeaderDescription({ description: ' tela de login ', pair_task: 'ABC-1 tela' })).toBe('tela de login');
  });

  it('sem descrição cai na tarefa do grupo; sem as duas, nada', () => {
    expect(sessionHeaderDescription({ description: '  ', pair_task: ' ABC-1 tela ' })).toBe('ABC-1 tela');
    expect(sessionHeaderDescription({ description: null, pair_task: null })).toBeNull();
    expect(sessionHeaderDescription({})).toBeNull();
  });
});

describe('clusterByPair', () => {
  const S = (name: string, gid: string | null = null, task: string | null = null) =>
    ({ name, pair_gid: gid, pair_task: task });

  it('sessão sem grupo vira linha solo', () => {
    const rows = clusterByPair([S('a'), S('b')]);
    expect(rows).toEqual([
      { kind: 'session', session: S('a'), gid: null },
      { kind: 'session', session: S('b'), gid: null },
    ]);
  });

  it('membros do mesmo gid viram header + linhas, na posição do 1º', () => {
    const rows = clusterByPair([S('a', 'g1', 'TICKET-0000'), S('solo'), S('b', 'g1')]);
    expect(rows[0]).toEqual({ kind: 'header', gid: 'g1', label: 'TICKET-0000', count: 2 });
    expect(rows[1]).toMatchObject({ kind: 'session', gid: 'g1' });
    expect(rows[2]).toMatchObject({ kind: 'session', gid: 'g1' });
    expect(rows[3]).toEqual({ kind: 'session', session: S('solo'), gid: null }); // solo depois
  });

  it('N grupos = N clusters distintos', () => {
    const rows = clusterByPair([S('a', 'g1'), S('c', 'g2'), S('b', 'g1'), S('d', 'g2')]);
    const headers = rows.filter((r) => r.kind === 'header');
    expect(headers.map((h: any) => h.gid)).toEqual(['g1', 'g2']);
  });

  it('label cai nos nomes quando não há task', () => {
    const rows = clusterByPair([S('front', 'g1'), S('back', 'g1')]);
    expect((rows[0] as any).label).toBe('front, back');
  });

  it('membro carrega o rótulo do cluster e o último é marcado (a pílula do trilho fecha nele)', () => {
    const rows = clusterByPair([S('a', 'g1', 'ABC-1'), S('b', 'g1')]);
    expect(rows[1]).toMatchObject({ label: 'ABC-1', ultimo: false });
    expect(rows[2]).toMatchObject({ label: 'ABC-1', ultimo: true });
  });
});

describe('railLabel', () => {
  it('primeiro pedaço em cima, o resto embaixo', () => {
    expect(railLabel('hangar-nav')).toEqual(['hangar', 'nav']);
    expect(railLabel('hangar')).toEqual(['hangar', '']);
    expect(railLabel('abc1234-design')).toEqual(['abc1234', 'design']);
  });
  it('corta seco em 8 nas duas linhas', () => {
    expect(railLabel('storefront-web')).toEqual(['storefro', 'web']);
    expect(railLabel('mailerdaemon-front-antigo')).toEqual(['mailerda', 'front-an']);
  });
  it('dentro do grupo, o pedaço que a CHAVE do grupo já diz sai (a tarefa cita os membros e não conta)', () => {
    expect(railLabel('api-1234', 'ABC-1234 — Evolução do editor')).toEqual(['api', '']);
    expect(railLabel('storefront-web', 'ABC-1234')).toEqual(['storefro', 'web']);
    expect(railLabel('api-1234', 'ABC-1234 — api-1234 faz o C#, storefront-web faz o front')).toEqual(['api', '']);
  });
  it('nome igual ao grupo inteiro não some', () => {
    expect(railLabel('abc-1234', 'ABC-1234')).toEqual(['abc', '1234']);
  });
  it('nome só de símbolos cai no nome cru; vazio nunca fica em branco', () => {
    expect(railLabel('---')).toEqual(['---', '']);
    expect(railLabel('')).toEqual(['?', '']);
  });
  it('acento é letra, não separador', () => {
    expect(railLabel('análise-app')).toEqual(['análise', 'app']);
    expect(railLabel('café')).toEqual(['café', '']);
  });
});

// A ordenação foi EXTRAÍDA (Sidebar + SessionList) justamente porque as duas listas já divergiram na
// ordenação no passado. Extrair sem fixar a ordem num teste deixaria o mesmo bug livre pra voltar —
// é isto que estes testes trancam.
describe('sortSessions', () => {
  const S = (name: string, state: State = 'idle') => ({ name, state });

  it('awaiting_input vem primeiro, independente do nome', () => {
    const out = sortSessions([S('aaa'), S('zzz', 'awaiting_input'), S('bbb')]);
    expect(out.map((s) => s.name)).toEqual(['zzz', 'aaa', 'bbb']);
  });

  it('desempata alfabeticamente dentro do mesmo grupo', () => {
    const out = sortSessions([S('charlie'), S('alpha'), S('bravo')]);
    expect(out.map((s) => s.name)).toEqual(['alpha', 'bravo', 'charlie']);
  });

  it('alfabético também ENTRE os que aguardam (não só entre os demais)', () => {
    const out = sortSessions([S('zeta', 'awaiting_input'), S('alfa', 'awaiting_input'), S('m')]);
    expect(out.map((s) => s.name)).toEqual(['alfa', 'zeta', 'm']);
  });

  it('working/idle/dead não se ordenam entre si — só awaiting_input sobe', () => {
    const out = sortSessions([S('d', 'dead'), S('c', 'working'), S('b', 'idle'), S('a', 'awaiting_input')]);
    expect(out.map((s) => s.name)).toEqual(['a', 'b', 'c', 'd']);
  });

  it('é estável: empate total preserva a ordem de entrada', () => {
    // Mesmo nome + mesmo estado = comparador devolve 0 nos dois critérios. `id` distingue quem é quem.
    const list = [
      { name: 'dup', state: 'idle' as State, id: 1 },
      { name: 'dup', state: 'idle' as State, id: 2 },
      { name: 'dup', state: 'idle' as State, id: 3 },
    ];
    expect(sortSessions(list).map((s) => s.id)).toEqual([1, 2, 3]);
  });

  it('não muta a entrada (devolve lista nova)', () => {
    const list = [S('zzz'), S('aaa')];
    const out = sortSessions(list);
    expect(list.map((s) => s.name)).toEqual(['zzz', 'aaa']);   // original intacto
    expect(out).not.toBe(list);
  });

  it('lista vazia -> lista vazia', () => {
    expect(sortSessions([])).toEqual([]);
  });
});

describe('bubblesFromTail', () => {
  const E = (id: string, kind: ChatEvent['kind'], text?: string) => ({ id, kind, text }) as ChatEvent;

  it('descarta o assistant_msg órfão antes do 1º user_msg', () => {
    // Janela REAL medida ao vivo numa sessão que acabou de usar ferramentas: a cauda de 8 começa num
    // assistant_msg cujo prompt ficou de fora. O card não pode desenhá-lo (resposta sem pergunta);
    // a rota TEM que devolvê-lo (é o que a espiada do hover procura). Daí o corte morar aqui.
    const tail = [
      E('1', 'assistant_msg', 'PIZZA-ANTERIOR'), E('2', 'user_msg', 'rode os comandos'),
      E('3', 'tool_use'), E('4', 'tool_result'), E('5', 'tool_use'), E('6', 'tool_result'),
    ];
    expect(bubblesFromTail(tail).map((e) => e.id)).toEqual(['2']);
  });

  it('mantém tudo quando a janela já começa num user_msg', () => {
    const tail = [E('1', 'user_msg', 'oi'), E('2', 'assistant_msg', 'olá'), E('3', 'tool_use')];
    expect(bubblesFromTail(tail).map((e) => e.id)).toEqual(['1', '2']);
  });

  it('sem user_msg na janela -> devolve as bolhas que houver (card vazio é pior)', () => {
    const tail = [E('1', 'assistant_msg', 'so resposta'), E('2', 'tool_use'), E('3', 'tool_result')];
    expect(bubblesFromTail(tail).map((e) => e.id)).toEqual(['1']);
  });

  it('filtra tool_use/tool_result e bolha sem texto', () => {
    const tail = [E('1', 'user_msg', 'oi'), E('2', 'assistant_msg'), E('3', 'tool_result'),
                  E('4', 'assistant_msg', 'pronto')];
    expect(bubblesFromTail(tail).map((e) => e.id)).toEqual(['1', '4']);
  });

  it('não muta a entrada', () => {
    const tail = [E('1', 'assistant_msg', 'orfa'), E('2', 'user_msg', 'oi')];
    bubblesFromTail(tail);
    expect(tail.map((e) => e.id)).toEqual(['1', '2']);
  });

  it('cauda vazia -> vazio', () => {
    expect(bubblesFromTail([])).toEqual([]);
  });
});

describe('ctxWindow', () => {
  it('mostra M inteiro quando exato (a janela do Opus5 aparecia como "1000k")', () => {
    expect(ctxWindow(1_000_000)).toBe('1M');
  });

  it('mostra decimal quando nao e M redondo', () => {
    expect(ctxWindow(1_500_000)).toBe('1.5M');
  });

  it('mantem k abaixo de 1M', () => {
    expect(ctxWindow(200_000)).toBe('200k');
    expect(ctxWindow(258_400)).toBe('258k');
  });

  it('nao regride para "1000k" logo abaixo de 1M', () => {
    // O corte tem que olhar o valor JA ARREDONDADO: testando o bruto em >= 1e6, 999_700
    // arredondava para "1000k" — exatamente o defeito que esta funcao existe pra evitar.
    expect(ctxWindow(999_700)).toBe('1M');
    expect(ctxWindow(999_499)).toBe('999k');
  });
});

describe('fileKind', () => {
  it('deriva o tipo da extensao, ignorando caixa', () => {
    expect(fileKind('1234-ab.PNG')).toBe('image');
    expect(fileKind('clip.mp4')).toBe('video');
    expect(fileKind('doc.pdf')).toBe('pdf');
  });

  it('extensao sem preview -> null (chip generico na galeria)', () => {
    expect(fileKind('app.ts')).toBeNull();
    expect(fileKind('Makefile')).toBeNull();
  });
});

describe('fmtBytes', () => {
  it('usa unidade binaria e so mostra decimal a partir de MB', () => {
    expect(fmtBytes(512)).toBe('512 B');
    expect(fmtBytes(2048)).toBe('2 KB');
    expect(fmtBytes(1024 * 1024 * 1.5)).toBe('1.5 MB');
    expect(fmtBytes(1024 * 1024)).toBe('1 MB');   // sem "1.0 MB"
    expect(fmtBytes(3 * 1024 ** 3)).toBe('3 GB');
  });
});

describe('providerName', () => {
  // Regressão: o desktop escrevia `provider === 'codex' ? 'Codex' : 'Claude'`, então uma sessão Pi
  // era rotulada "Claude" no painel de contexto.
  it('names the third provider instead of falling back to Claude', () => {
    expect(providerName('pi')).toBe('Pi');
  });

  it('names the fourth provider (kimi) instead of falling back to Claude', () => {
    expect(providerName('kimi')).toBe('Kimi');
  });

  it('keeps Claude and Codex byte-identical', () => {
    expect(providerName('claude')).toBe('Claude');
    expect(providerName('codex')).toBe('Codex');
  });

  it('falls back to Claude when the field is absent (backend default)', () => {
    expect(providerName(undefined)).toBe('Claude');
    expect(providerName(null)).toBe('Claude');
  });
});

describe('providerTag', () => {
  it('marca só as sessões que NÃO são Claude', () => {
    expect(providerTag('pi')).toBe('Pi');
    expect(providerTag('codex')).toBe('Codex');
    expect(providerTag('kimi')).toBe('Kimi');
  });

  it('não marca Claude (maioria das linhas — chip em todas seria ruído)', () => {
    expect(providerTag('claude')).toBeNull();
    expect(providerTag(undefined)).toBeNull();
    expect(providerTag(null)).toBeNull();
  });

  it('provider desconhecido não vira um chip "Claude" mentiroso', () => {
    expect(providerTag('gemini' as any)).toBeNull();
  });
});

describe('isOrq', () => {
  it('reconhece só a linha do orquestrador sem LLM', () => {
    expect(isOrq({ provider: 'orq' })).toBe(true);
    expect(isOrq({ provider: 'claude' })).toBe(false);
    expect(isOrq({ provider: 'codex' })).toBe(false);
    expect(isOrq({ provider: undefined })).toBe(false);
    expect(isOrq({ provider: null })).toBe(false);
    expect(isOrq({})).toBe(false);
  });

  it('o orquestrador tem nome próprio, não cai no "Claude"', () => {
    expect(providerName('orq')).toBe('Orq');
    expect(providerTag('orq')).toBe('Orq');
  });
});

describe('untrackedReason', () => {
  it('Pi e Kimi: transcript tardio é normal antes do 1º turno', () => {
    expect(untrackedReason('pi')).toContain('1º turno');
    expect(untrackedReason('kimi')).toContain('1º turno');
    expect(untrackedReason('kimi')).toContain('Kimi');
  });

  it('Claude (e default): o problema é a falta de --session-id', () => {
    expect(untrackedReason('claude')).toContain('--session-id');
    expect(untrackedReason(undefined)).toContain('--session-id');
  });
});

describe('summarizeText', () => {
  it('não parte emoji no meio ao truncar', () => {
    // slice() corta por unidade UTF-16 e deixava meio emoji órfão antes do "…".
    expect(summarizeText('😀abc', 2)).toBe('😀…');
    expect(Array.from(summarizeText('a😀b😀c😀d', 4)).length).toBe(4);
  });

  it('deixa passar o que cabe no limite', () => {
    expect(summarizeText('abc', 5)).toBe('abc');
    expect(summarizeText('abcde', 5)).toBe('abcde');   // fronteira: == max fica inteiro
  });

  it('corta em max chars CONTANDO o reticencia', () => {
    expect(summarizeText('abcdef', 5)).toBe('abcd…');
    expect(summarizeText('abcdef', 5)).toHaveLength(5);
  });

  it('achata quebra de linha num espaco (a linha do chat e nowrap)', () => {
    expect(summarizeText('foo\n  bar\tbaz  ')).toBe('foo bar baz');
  });
});

describe('summarizeToolInput', () => {
  it('lançamento nativo do Codex resume a tarefa e nunca usa a mensagem cifrada', () => {
    const message = `gAAAA${'x'.repeat(80)}`;
    for (const name of ['spawn_agent', 'collaboration.spawn_agent', 'multi_agent.spawn_agent', 'functions.spawn_agent']) {
      expect(summarizeToolInput(name, { message, task_name: 'revisar-painel', description: 'Revisar painel', agent_type: 'worker' })).toBe('revisar-painel');
      expect(summarizeToolInput(name, { message, description: 'Revisar painel' })).toBe('Revisar painel');
      expect(summarizeToolInput(name, { message })).toBe('');
    }
    expect(summarizeToolInput('other.spawn_agent', { message })).toContain('gAAAA');
  });

  it('mostra o VALOR cru, sem prefixo de chave', () => {
    expect(summarizeToolInput('Read', { file_path: '/tmp/x.ts' })).toBe('/tmp/x.ts');
    expect(summarizeToolInput('Write', { path: '/tmp/y.ts' })).toBe('/tmp/y.ts');
    expect(summarizeToolInput('Bash', { command: 'npm test' })).toBe('npm test');
    expect(summarizeToolInput('PowerShell', { description: 'Listar', command: 'Get-ChildItem' })).toBe('Get-ChildItem');
    expect(familiaTool('PowerShell')).toBe('rodou');
    // `exec` é o Bash do Codex. O comando sai do código pelo backend; sem ele, sobra o código —
    // que é o que foi executado, e é melhor que uma linha em branco.
    expect(summarizeToolInput('exec', { command: 'echo oi', code: 'const r = await tools…' }))
      .toBe('echo oi');
    expect(summarizeToolInput('exec', { code: 'const r = await tools.write_stdin({…});' }))
      .toBe('const r = await tools.write_stdin({…});');
    // Plano do Codex: a linha diz em que passo ele está. Sem isto todas as revisões do plano
    // mostravam o mesmo código JavaScript.
    expect(summarizeToolInput('update_plan', { plan: [
      { step: 'Criar notas.md', status: 'completed' },
      { step: 'Editar notas.md', status: 'in_progress' },
    ] })).toBe('Editar notas.md');
    // Nenhum em andamento (plano recém-aberto ou já fechado) -> o primeiro passo.
    expect(summarizeToolInput('update_plan', { plan: [{ step: 'Só um', status: 'pending' }] }))
      .toBe('Só um');
    // Plano ilegível não deixa a linha vazia: sobra o código, como no exec.
    expect(summarizeToolInput('update_plan', { code: 'await tools.update_plan({…})' }))
      .toBe('await tools.update_plan({…})');
    // Chamada NÃO embrulhada em código: os argumentos chegam em JSON, e o comando está em `cmd`.
    // Sem este caso o ramo do exec devolvia linha VAZIA, que é o que ele existe pra evitar.
    expect(summarizeToolInput('exec_command', { cmd: 'rg -n foo', workdir: '/tmp' }))
      .toBe('rg -n foo');
    // Nem `command`, nem `cmd`, nem `code`: o ramo se cala e o genérico acha o campo saliente.
    expect(summarizeToolInput('write_stdin', { session_id: 84850, chars: '' }))
      .toBe('84850');
    // Patch multi-arquivo conta "arquivos", como Read/Edit — não "itens".
    expect(summarizeToolInput('apply_patch', { file_path: ['/a.ts', '/b.ts', '/c.ts'] }))
      .toContain('arquivos');
    expect(summarizeToolInput('WebSearch', { query: 'svelte 5 runes' })).toBe('svelte 5 runes');
    expect(summarizeToolInput('WebFetch', { url: 'https://x.dev' })).toBe('https://x.dev');
  });

  it('ToolSearch mostra as ferramentas carregadas, nao o "select:" cru', () => {
    // A linha util e QUAIS ferramentas entraram; o prefixo `select:` colado nos nomes (o que o
    // fallback generico produzia) nao diz nada a quem le o chat.
    expect(summarizeToolInput('ToolSearch', { query: 'select:WebSearch,WebFetch' }))
      .toBe('WebSearch, WebFetch');
    // Busca por palavra: passa reto, como qualquer texto.
    expect(summarizeToolInput('ToolSearch', { query: 'notebook jupyter' })).toBe('notebook jupyter');
    // Lista longa: nao pode cortar o ultimo nome no meio SEM dizer quantos ficaram de fora — aqui
    // vale a forma dos vizinhos (WebSearch/WebFetch com varias queries).
    const muitos = summarizeToolInput('ToolSearch', {
      query: 'select:WebSearch,WebFetch,Read,Write,Edit,Bash,Grep,Glob,Task,NotebookEdit',
    });
    expect(muitos).toContain('ferramentas');
    // Vazio de verdade continua vazio (o cartao fica sem resumo, nunca com lixo).
    expect(summarizeToolInput('ToolSearch', { query: 'select:,,' })).toBe('');
    // Espaco depois dos dois-pontos NAO pode devolver o `select:` cru pra tela.
    expect(summarizeToolInput('ToolSearch', { query: ' select: WebSearch, WebFetch' }))
      .toBe('WebSearch, WebFetch');
    // `query` de outro tipo (outro provedor, outra versao) vira linha VAZIA, nunca "[object Object]".
    expect(summarizeToolInput('ToolSearch', { query: { select: ['WebSearch'] } })).toBe('');
  });

  it('Read anexa o recorte lido entre parenteses', () => {
    expect(summarizeToolInput('Read', { file_path: '/a.ts', limit: 500 })).toBe('/a.ts (limit=500)');
    expect(summarizeToolInput('Read', { file_path: '/a.ts', offset: 10, limit: 20 })).toBe('/a.ts (offset=10, limit=20)');
    expect(summarizeToolInput('Read', { file_path: '/a.ts', offset: 0 })).toBe('/a.ts');   // 0 nao e recorte
  });

  it('AskUserQuestion mostra a pergunta, nunca [object Object]', () => {
    // `questions` e lista de OBJETOS: no fallback generico o card saia "AskUserQuestion
    // [object Object]" (visto numa sessao Kimi). As opcoes ficam com o stepper, que abre por cima.
    const input = { questions: [{ question: 'O README deve ter 1 ou 2 linhas?', header: 'README',
                                  options: [{ label: '1 linha' }, { label: '2 linhas' }] }] };
    expect(summarizeToolInput('AskUserQuestion', input)).toBe('O README deve ter 1 ou 2 linhas?');
    expect(summarizeToolInput('ask_question', input)).toBe('O README deve ter 1 ou 2 linhas?');
    expect(summarizeToolInput('AskUserQuestion', { questions: [] })).toBe('');
    // Forma inesperada vira linha vazia, nunca o mesmo "[object Object]" um nivel mais fundo.
    expect(summarizeToolInput('AskUserQuestion', { questions: [{ question: { t: 'x' } }] })).toBe('');
    expect(summarizeToolInput('AskUserQuestion', { questions: ['cru'] })).toBe('');
    expect(summarizeToolInput('AskUserQuestion', { questions: 'nao e lista' })).toBe('');
  });

  it('Grep/Glob mostram o padrao entre aspas (nao o diretorio), com o onde depois', () => {
    expect(summarizeToolInput('Grep', { pattern: 'foo', path: '/tmp' })).toBe('"foo" em /tmp');
    expect(summarizeToolInput('Glob', { pattern: '**/*.ts' })).toBe('"**/*.ts"');
  });

  it('corta valor unico em 72 chars', () => {
    const out = summarizeToolInput('Bash', { command: 'x'.repeat(200) });
    expect(out).toBe(`${'x'.repeat(71)}\u2026`);
    expect(out).toHaveLength(72);
  });

  it('varias queries: 1a em 48 + contador mudo', () => {
    expect(summarizeToolInput('WebSearch', { queries: ['a', 'b', 'c'] })).toBe('a (+2 consultas)');
    const long = 'y'.repeat(100);
    expect(summarizeToolInput('WebSearch', { queries: [long, 'b'] })).toBe(`${'y'.repeat(47)}\u2026 (+1 consultas)`);
  });

  it('uma query so na lista usa o limite cheio de 72', () => {
    expect(summarizeToolInput('WebSearch', { queries: ['z'.repeat(100)] })).toBe(`${'z'.repeat(71)}\u2026`);
  });

  it('escolhe a chave saliente, nao a 1a do objeto', () => {
    expect(summarizeToolInput('Task', { subagent_type: 'x', description: 'mapear a UI' })).toBe('mapear a UI');
  });

  it('sem input / sem valor -> sem resumo', () => {
    expect(summarizeToolInput('Bash', null)).toBe('');
    expect(summarizeToolInput('Bash', {})).toBe('');
    expect(summarizeToolInput('Read', { file_path: '' })).toBe('');
  });
});

describe('toolPhase', () => {
  it('sem tool_result ainda -> rodando', () => {
    expect(toolPhase(null)).toBe('pending');
    expect(toolPhase(undefined)).toBe('pending');
  });
  it('resultado normal -> concluido; is_error -> erro', () => {
    expect(toolPhase({})).toBe('done');
    expect(toolPhase({ is_error: false })).toBe('done');
    expect(toolPhase({ is_error: true })).toBe('error');
  });
});

describe('summarizeToolResult', () => {
  it('a frase muda por ferramenta (mesmo vocabulario do pacote)', () => {
    const tres = 'a\nb\nc';
    expect(summarizeToolResult({ result: tres }, 'Bash')).toBe('Pronto (3 linhas)');
    expect(summarizeToolResult({ result: tres }, 'Read')).toBe('3 linhas carregadas');
    expect(summarizeToolResult({ result: tres }, 'Grep')).toBe('3 linhas retornadas');
    expect(summarizeToolResult({ result: tres })).toBe('3 linhas retornadas');
  });

  it('singular em cada frase', () => {
    expect(summarizeToolResult({ result: 'so uma' }, 'Bash')).toBe('Pronto (1 linha)');
    expect(summarizeToolResult({ result: 'so uma' }, 'Read')).toBe('1 linha carregada');
    expect(summarizeToolResult({ result: 'so uma' })).toBe('1 linha retornada');
  });

  it('erro mostra a PRIMEIRA LINHA do erro no lugar da contagem', () => {
    expect(summarizeToolResult({ result: 'File does not exist.\nstack\nstack', is_error: true }, 'Read'))
      .toBe('File does not exist.');
  });

  it('erro longo tambem respeita o limite de 72', () => {
    expect(summarizeToolResult({ result: 'e'.repeat(100), is_error: true })).toBe(`${'e'.repeat(71)}\u2026`);
  });

  it('erro sem texto ainda diz que falhou', () => {
    expect(summarizeToolResult({ result: '  ', is_error: true })).toBe('Falhou');
  });

  it('resultado vazio (comando mudo) -> Pronto; ainda rodando -> nada', () => {
    expect(summarizeToolResult({ result: '   \n ' }, 'Bash')).toBe('Pronto');
    expect(summarizeToolResult(null)).toBe('');
    expect(summarizeToolResult(undefined)).toBe('');
  });
});

describe('toolGroupLabel', () => {
  it('todas do mesmo tipo -> o nome delas', () => {
    expect(toolGroupLabel(['Read', 'Read', 'Read'])).toBe('Read');
  });
  it('misturadas -> rotulo generico', () => {
    expect(toolGroupLabel(['Read', 'Bash'])).toBe('Ferramentas');
  });
  it('sem nome -> nao quebra', () => {
    expect(toolGroupLabel([null, null])).toBe('Tool');
    expect(toolGroupLabel([null, 'Read'])).toBe('Ferramentas');
  });
});

describe('toolGroupTitulo', () => {
  it('description do Bash vence a contagem', () => {
    expect(toolGroupTitulo([
      { tool_name: 'Read', tool_input: { file_path: 'a.py' } },
      { tool_name: 'Bash', tool_input: { command: 'uv run pytest', description: 'Roda a suíte' } },
    ])).toBe('Roda a suíte');
  });
  it('sem description -> contagem por família, primeira letra maiúscula', () => {
    expect(toolGroupTitulo([
      { tool_name: 'Read' }, { tool_name: 'Read' }, { tool_name: 'Grep' }, { tool_name: 'mcp__x' },
    ])).toBe('Leu 2 arquivos · fez 1 busca · 1 outra');
  });
  it('verbo por família e nome cru pro resto', () => {
    expect(toolVerbo('Bash')).toBe('Rodou');
    expect(toolVerbo('mcp__x')).toBe('mcp__x');
  });
});

describe('toolGroupCounts', () => {
  it('so concluidas', () => {
    expect(toolGroupCounts(['done', 'done', 'done'])).toBe('3 concluídos');
    expect(toolGroupCounts(['done'])).toBe('1 concluído');
  });
  it('mistura na ordem rodando -> ok -> erro', () => {
    expect(toolGroupCounts(['done', 'error', 'pending', 'done'])).toBe('1 rodando • 2 concluídos • 1 com erro');
  });
  it('lista vazia -> nada', () => {
    expect(toolGroupCounts([])).toBe('');
  });
});

describe('splitTodoBlock', () => {
  const panel = [
    'Todos (11/13)',
    '├─ ✓ Avisar back: revisar DDL',
    '├─ ◐ Virando o store pro BFF',
    '└─ +3 more (3 completed)',
  ].join('\n');

  it('separa cabeçalho, árvore e o resto', () => {
    const out = splitTodoBlock(`Antes\n\n${panel}\n\nDepois`)!;
    expect(out.head).toBe('Todos (11/13)');
    expect(out.body.split('\n')).toHaveLength(3);
    expect(out.rest).toBe('Antes\n\n\nDepois');
  });

  it('prosa sem painel não casa', () => {
    expect(splitTodoBlock('Fechei os Todos (11/13) hoje.')).toBeNull();
  });

  it('cabeçalho sem árvore não casa (pode ser prosa)', () => {
    expect(splitTodoBlock('Todos (11/13)\nsegue o baile')).toBeNull();
  });

  // Painel do KIMI (0.37.2, medido em screenshots de 19/08/2026): cabeçalho "Todo" seco, sem
  // contador, e itens com o glifo de status ✓/●/○ — nada de árvore box-drawing.
  const panelKimi = [
    'Todo',
    '✓ Feature: troca de modelo Kimi (commit 3635b559)',
    '● Chip mandar agora não some',
    '○ Popover transparente demais',
  ].join('\n');

  it('formato kimi: separa cabeçalho, itens e o resto', () => {
    const out = splitTodoBlock(`Escrevendo antes\n${panelKimi}`)!;
    expect(out.head).toBe('Todo');
    expect(out.body.split('\n')).toHaveLength(3);
    expect(out.rest).toBe('Escrevendo antes');
  });

  it('formato kimi: "Todo" sozinho não casa (pode ser prosa)', () => {
    expect(splitTodoBlock('Todo\nna verdade era outra coisa')).toBeNull();
  });
});

describe('parseImageMessage', () => {
  const cap = 'olha esse bug ai';
  it('lê o formato que o app digita (uma linha, N paths)', () => {
    const out = parseImageMessage(`${cap} — 📎 imagem: /up/a.png 📎 imagem: /up/b.png`)!;
    expect(out.caption).toBe(cap);
    expect(out.filenames).toEqual(['a.png', 'b.png']);
  });
  it('tira o basename de caminho do WINDOWS (só barra invertida)', () => {
    // O marcador carrega o caminho NATIVO da sessão. No Windows ele não tem `/` nenhum, e o split
    // só por `/` devolvia o caminho inteiro como basename: a URL virava
    // `/uploads/C%3A%5C…`, o backend respondia 400 e a foto aparecia quebrada no celular.
    const out = parseImageMessage(
      `${cap} — 📎 imagem: C:\\cockpit\\.hangar-uploads\\1787356601-230c76.png`,
    )!;
    expect(out.caption).toBe(cap);
    expect(out.filenames).toEqual(['1787356601-230c76.png']);
  });
  it('conta os marcadores pra quem desenha descontar a foto que já veio do transcript', () => {
    // Hoje o Claude Code deixa o path da foto absorvida ESCRITO: marcadores == filenames, e a
    // bolha somava path + transcript — a mesma imagem duas vezes (medido 14/09/2026).
    expect(parseImageMessage(`${cap} — 📎 imagem: /up/a.png`)!.marcadores).toBe(1);
    expect(parseImageMessage(`${cap} — 📎 imagem: /up/a.png 📎 imagem: /up/b.png`)!.marcadores).toBe(2);
    // Formato antigo: o último path some e sobra o marcador pendurado.
    const antigo = parseImageMessage(`${cap} — 📎 imagem:\n/up/a.png 📎 imagem:`)!;
    expect(antigo.marcadores).toBe(2);
    expect(antigo.filenames).toEqual(['a.png']);
  });
  it('lê o formato REESCRITO pelo Claude Code (prefixo, quebra de linha, último path consumido)', () => {
    // Sem isto a bolha que SOBRA no chat (a do transcript) mostrava os caminhos em texto cru --
    // era a metade feia do par duplicado que o usuário viu em 03/08/2026.
    const out = parseImageMessage(`[Image #1]${cap} — 📎 imagem:\n/up/a.png 📎 imagem:`)!;
    expect(out.caption).toBe(cap);
    expect(out.filenames).toEqual(['a.png']);
  });
  it('uma foto só, path consumido pelo agente: legenda limpa e lista vazia', () => {
    // O caso MAIS comum do celular: uma foto. O Claude Code a absorve como anexo real e apaga o
    // path, deixando o marcador pendurado. Devolver null aqui jogava a bolha pro texto cru.
    const out = parseImageMessage(`[Image #1]${cap} — 📎 imagem:`)!;
    expect(out.caption).toBe(cap);
    expect(out.filenames).toEqual([]);
  });
  it('sem marcador não é mensagem de imagem', () => {
    expect(parseImageMessage('só texto')).toBeNull();
  });
  it('vídeo com fala e sem quadros: a fala não gruda no nome do vídeo', () => {
    const out = parseImageMessage('veja — 📎 arquivo: /up/1-v.mp4 fala do vídeo: "abre a pasta src/app e roda"')!;
    expect(out.caption).toBe('veja');
    expect(out.files).toEqual(['1-v.mp4']);
    expect(out.filenames).toEqual([]);
    const en = parseImageMessage('look — 📎 file: C:\\p\\.hangar-uploads\\1-v.mp4 video speech: "hi there"')!;
    expect(en.files).toEqual(['1-v.mp4']);
  });
  it('vídeo com quadros e fala: a fala sai do último quadro', () => {
    const out = parseImageMessage('veja — 📎 arquivo: /up/1-v.mp4 📎 imagem: /up/f1.jpg 📎 imagem: /up/f2.jpg fala do vídeo: "a/b c"')!;
    expect(out.files).toEqual(['1-v.mp4']);
    expect(out.filenames).toEqual(['f1.jpg', 'f2.jpg']);
    expect(out.marcadores).toBe(2);
  });
  it('imagem e arquivo juntos: o arquivo sai à parte, não vira miniatura', () => {
    const out = parseImageMessage('veja — 📎 imagem: /up/1-a.png 📎 arquivo: /up/2-b.txt')!;
    expect(out.caption).toBe('veja');
    expect(out.filenames).toEqual(['1-a.png']);
    expect(out.files).toEqual(['2-b.txt']);
    expect(out.marcadores).toBe(1);
    const en = parseImageMessage('look — 📎 image: /up/1-a.png 📎 file: /up/2-b.txt')!;
    expect([en.caption, en.filenames, en.files, en.marcadores]).toEqual(['look', ['1-a.png'], ['2-b.txt'], 1]);
    const so = parseImageMessage('📎 arquivo: C:\\up\\3-c.zip')!;
    expect(so.filenames).toEqual([]);
    expect(so.files).toEqual(['3-c.zip']);
  });
  it('marcador dentro de um bloco citado é texto: só vale o que vem depois do último bloco', () => {
    const c = contextRefsFixtures.parse.find((x) => x.name === 'marcador de anexo dentro do bloco')!;
    const out = parseImageMessage(c.message)!;
    expect(out.filenames).toEqual(['a.png']);
    expect(out.marcadores).toBe(1);
    expect(out.caption.startsWith('<hangar-ref ')).toBe(true);
    expect(out.caption.endsWith('oi')).toBe(true);
    // Sem anexo depois do bloco, nada de miniatura.
    const withoutAttachment = c.message.slice(0, c.message.indexOf('</hangar-ref>') + '</hangar-ref>'.length);
    expect(parseImageMessage(withoutAttachment)).toBeNull();
  });
});

describe('formatacao segue o idioma', () => {
  // Troca o locale pelo MESMO caminho que a tela usa: localeAtual() chama getLocale() do
  // Paraglide, e overwriteGetLocale e o hook oficial do runtime pra substituir a resolucao em
  // teste (a tela escolhe via setLocale, mas em teste nao ha reload). As mensagens m.* leem
  // getLocale() a cada chamada, entao o hook cobre as duas pontas.
  it('relativeTime devolve "agora" em pt e "now" em en', () => {
    const fixed = Date.UTC(2026, 0, 1, 12);
    vi.useFakeTimers();
    vi.setSystemTime(fixed);
    try {
      overwriteGetLocale(() => 'pt');
      expect(relativeTime(fixed / 1000)).toBe('agora');
      overwriteGetLocale(() => 'en');
      expect(relativeTime(fixed / 1000)).toBe('now');
    } finally { vi.useRealTimers(); }
  });

  it('intlLocale devolve etiqueta BCP-47 com regiao', () => {
    overwriteGetLocale(() => 'pt');
    expect(intlLocale()).toBe('pt-BR');
    overwriteGetLocale(() => 'en');
    expect(intlLocale()).toBe('en-US');
  });

  it('rotuloEstado cobre os quatro estados nos dois idiomas', () => {
    for (const st of ['working', 'idle', 'awaiting_input', 'dead'] as const) {
      overwriteGetLocale(() => 'pt');
      expect(rotuloEstado(st)).not.toBe('');
      overwriteGetLocale(() => 'en');
      expect(rotuloEstado(st)).not.toBe('');
    }
  });
});

describe('parseCanal', () => {
  it('tira o rótulo do começo e devolve o corpo sem ele', () => {
    expect(parseCanal('[vigia] ARMADA sobre: x')).toEqual({ canal: 'vigia', text: 'ARMADA sobre: x' });
  });

  it('link markdown no começo NÃO é canal (o rótulo do link se perderia)', () => {
    expect(parseCanal('[log](https://ex.com/a) caiu de novo')).toBeNull();
  });

  it('colchete no meio da frase e rótulo longo demais não viram etiqueta', () => {
    expect(parseCanal('olha isso [um aparte] aqui')).toBeNull();
    expect(parseCanal('[rotulo-comprido-demais-pra-etiqueta] x')).toBeNull();
  });
});

describe('parseFilePaths', () => {
  it('reconhece caminho do Windows, inclusive dois seguidos e com espaço no nome', () => {
    const a = String.raw`C:\Users\Admin\Temp\scratchpad\1-externo-card.png`;
    const b = String.raw`C:\Users\Admin\Área de trabalho\2-documento aberto.png`;
    const text = `Card: ${a} ${b}. Não: x${a}`;
    expect(parseFilePaths(text).map(({ path, name, kind }) => ({ path, name, kind }))).toEqual([
      { path: a, name: '1-externo-card.png', kind: 'image' },
      { path: b, name: '2-documento aberto.png', kind: 'image' },
    ]);
    expect(hideAttachmentPaths(`Card: ${a}`, parseFilePaths(a))).toBe('Card: 1-externo-card.png');
    // Barra misturada: o pedaço depois da contrabarra não vira um caminho relativo à parte.
    const mixed = String.raw`C:\Users\Admin\shots/a.png`;
    expect(parseFilePaths(`Print: ${mixed}`).map((r) => r.path)).toEqual([mixed]);
    expect(parseFilePaths('file:///C:/a/b.png https://x.com/C:/a.png')).toEqual([]);
    const started = performance.now();
    parseFilePaths('C:\\'.repeat(10000));
    // Teto largo: a varredura quadrática levava ~1,4 s; a linear, poucos ms.
    expect(performance.now() - started).toBeLessThan(500);
  });

  it('reconhece documentos para baixar sem transformar código em anexo', () => {
    const paths = parseFilePaths('[Relatório](</tmp/Relatório final.docx>) e docs/tabela.xlsx, /tmp/slides.odp. /tmp/app.ts /tmp/main.py /tmp/lib.rs');
    expect(paths.map(({ path, kind }) => ({ path, kind }))).toEqual([
      { path: '/tmp/Relatório final.docx', kind: 'document' },
      { path: '/tmp/slides.odp', kind: 'document' },
      { path: 'docs/tabela.xlsx', kind: 'document' },
    ]);
  });
  it('crase fecha o caminho — dois nomes em código numa frase não viram um path só', () => {
    const t = 'Li `/proc/smaps_rollup`, e nada mudou; `.scratch/` e `t2-cat-detalhe.png` já estavam.';
    expect(parseFilePaths(t)).toEqual([]);
    expect(parseFilePaths('veja `/tmp/a b.png` aqui').map((r) => r.path)).toEqual(['/tmp/a b.png']);
  });

  it('pontuação colada no fim da frase não engole o caminho', () => {
    // Mesmo fim de caminho que o `_ABS_RE` de arquivosCitados: quem suprime o chip e quem desenha
    // a miniatura têm de concordar, senão "salvei em /tmp/x.png." some das duas.
    expect(parseFilePaths('Salvei em /tmp/print.png.').map((r) => r.path)).toEqual(['/tmp/print.png']);
    expect(parseFilePaths('Aqui: /tmp/foto.jpg; pronto').map((r) => r.path)).toEqual(['/tmp/foto.jpg']);
    expect(parseFilePaths('Veja /tmp/foto.jpg: pronto').map((r) => r.path)).toEqual(['/tmp/foto.jpg']);
    expect(parseFilePaths('Veja sub/dir/foto.png.').map((r) => r.path)).toEqual(['sub/dir/foto.png']);
    expect(parseFilePaths('backup /tmp/a.png.bak aqui')).toEqual([]);
  });

  it('espaço seguido de barra começa outro caminho', () => {
    expect(parseFilePaths('Ver /tmp/app.ts e /tmp/a.png').map((r) => r.path)).toEqual(['/tmp/a.png']);
    expect(parseFilePaths('/a/06 x.png /b/07.png').map((r) => r.path)).toEqual(['/a/06 x.png', '/b/07.png']);
  });
});

describe('arquivos para baixar', () => {
  it('zip, csv e txt viram anexo; código e markdown não', () => {
    const t = '/tmp/pacote.zip /tmp/dados.csv /tmp/notas.txt /tmp/LEIA.md /tmp/app.ts';
    expect(parseFilePaths(t).map(({ path, kind }) => ({ path, kind }))).toEqual([
      { path: '/tmp/pacote.zip', kind: 'document' },
      { path: '/tmp/dados.csv', kind: 'document' },
      { path: '/tmp/notas.txt', kind: 'document' },
    ]);
  });
});

describe('codeCitation', () => {
  it('nome solto de csv/txt segue chip; com pasta vira anexo; mídia solta segue como antes', () => {
    expect(codeCitation('data.csv')).toBe(true);
    expect(codeCitation('notas.txt')).toBe(true);
    expect(codeCitation('src/app.ts')).toBe(true);
    expect(codeCitation('/tmp/data.csv')).toBe(false);
    expect(codeCitation('docs/data.csv')).toBe(false);
    expect(codeCitation('foto.png')).toBe(false);
  });

  it('csv/txt com número de linha é referência a código, não anexo', () => {
    expect(codeCitation('/tmp/log.txt', 12)).toBe(true);
    expect(parseFilePaths('veja /tmp/log.txt:12 e /tmp/dados.csv').map((r) => r.path)).toEqual(['/tmp/dados.csv']);
    const t = 'Gerei /tmp/a.csv; a linha ruim é /tmp/a.csv:12';
    expect(hideAttachmentPaths(t, parseFilePaths(t))).toBe('Gerei a.csv; a linha ruim é /tmp/a.csv:12');
  });
});

describe('hideAttachmentPaths', () => {
  const hide = (t: string) => hideAttachmentPaths(t, parseFilePaths(t));

  it('linha só com caminhos some; o resto fica', () => {
    const t = 'Prints prontos.\n\n/home/j/pdf/06-viewer.png /home/j/pdf/07-leitor.png\n\nConfere?';
    expect(hide(t)).toBe('Prints prontos.\n\nConfere?');
  });

  it('caminho no meio da frase vira o nome do arquivo', () => {
    expect(hide('Salvei em /tmp/print.png. Veja.')).toBe('Salvei em print.png. Veja.');
    expect(hide('Gerei `docs/rel.pdf` agora')).toBe('Gerei `rel.pdf` agora');
    expect(hide('O [relatório](</tmp/Relatório final.docx>) saiu')).toBe('O relatório saiu');
    expect(hide('Tela ![antes](/tmp/a.png) e depois')).toBe('Tela antes e depois');
  });

  it('item de lista só com caminho some', () => {
    expect(hide('Arquivos:\n- /tmp/a.png\n- `/tmp/b.zip`\nFim')).toBe('Arquivos:\nFim');
  });

  it('bloco de código e caminho de código ficam intactos', () => {
    const t = '```\n/tmp/a.png\n```\nVer /tmp/app.ts e /tmp/a.png';
    expect(hide(t)).toBe('```\n/tmp/a.png\n```\nVer /tmp/app.ts e a.png');
  });

  it('código inline com mais que o caminho fica intacto', () => {
    const t = 'Rode `rsync /tmp/a.zip host:` e pronto';
    expect(hide(t)).toBe(t);
  });

  it('caminho parecido mais longo não é cortado', () => {
    const t = 'Ver /tmp/a.png e /tmp/a.png.bak';
    expect(hide(t)).toBe('Ver a.png e /tmp/a.png.bak');
  });
});

describe('separarComando', () => {
  it('quebra em ; && || e linha, sem mexer em aspas nem em $( )', () => {
    expect(separarComando('f=$(ls -t *.log | head -1); echo "a;b" && wc -l "$f" || true')).toEqual([
      'f=$(ls -t *.log | head -1)', 'echo "a;b"', '&& wc -l "$f"', '|| true']);
    expect(separarComando("cd x && (a; b) | tee 'c && d'")).toEqual(['cd x', "&& (a; b) | tee 'c && d'"]);
  });
});

describe('nomeFerramenta', () => {
  it('encurta o nome de MCP e deixa o resto como veio', () => {
    expect(nomeFerramenta('mcp__hangar-computer-control__objetivo')).toBe('computer-control · objetivo');
    expect(nomeFerramenta('mcp__jev__ask')).toBe('jev · ask');
    expect(nomeFerramenta('Bash')).toBe('Bash');
  });
});

describe('terminalToolName', () => {
  it('edição vira Update e MCP ganha o "(MCP)" do Claude Code', () => {
    expect(terminalToolName('Edit')).toBe('Update');
    expect(terminalToolName('apply_patch')).toBe('Update');
    expect(terminalToolName('mcp__pmedico__progresso')).toBe('pmedico - progresso (MCP)');
    expect(terminalToolName('mcp__hangar-computer-control__objetivo')).toBe('computer-control - objetivo (MCP)');
    expect(terminalToolName('Bash')).toBe('Bash');
  });
  it('ferramenta de arquivo na pele terminal: leitura, escrita e edição', () => {
    for (const t of ['Read', 'NotebookRead', 'Write', 'Edit', 'MultiEdit', 'NotebookEdit', 'apply_patch']) expect(terminalFileTool(t)).toBe(true);
    expect(terminalFileTool('Bash')).toBe(false);
    expect(terminalFileTool(null)).toBe(false);
  });
});


describe('formatElapsed', () => {
  it('distingue tempo desconhecido, zero, minutos e horas sem somar tarefas', () => {
    overwriteGetLocale(() => 'pt');
    expect([undefined, null, -1, NaN].map(formatElapsed)).toEqual(['—', '—', '—', '—']);
    expect([0, 59, 60, 3599, 5400].map(formatElapsed)).toEqual(['0 s', '59 s', '1 min', '59 min', '1 h 30 min']);
  });
});

describe('splitTerminalRun', () => {
  const t = (tool_name: string, command?: string) => ({ tool_name, tool_input: command ? { command } : null });
  const shape = (run: ReturnType<typeof t>[]) =>
    splitTerminalRun(run).map((p) => (p.kind === 'fold' ? p.tools.map((x) => x.tool_name) : p.tool.tool_name));

  it('buscas, leituras, MCP e comandos seguidos viram um bloco; edição e gravação ficam soltas', () => {
    const run = [t('Read'), t('Grep'), t('Bash', 'make'), t('Edit'), t('Glob'), t('mcp__hangar__send'), t('Write'), t('Read')];
    expect(shape(run)).toEqual([['Read', 'Grep', 'Bash'], 'Edit', ['Glob', 'mcp__hangar__send'], 'Write', ['Read']]);
  });

  it('agente e carregador de ferramentas não dobram', () => {
    expect(shape([t('Agent'), t('ToolSearch'), t('Bash', 'ls')])).toEqual(['Agent', 'ToolSearch', ['Bash']]);
  });

  it('lista vazia devolve lista vazia', () => {
    expect(splitTerminalRun([])).toEqual([]);
  });

  it('a chamada de MCP de plugin fica sozinha entre duas dobras', () => {
    const run = [t('Bash', 'make'), t('mcp__pmedico__progresso'), t('Bash', 'make'), t('mcp__ai-memory__memory_status')];
    const parts = splitTerminalRun(run, ['pmedico'])
      .map((p) => (p.kind === 'fold' ? p.tools.map((x) => x.tool_name) : p.tool.tool_name));
    expect(parts).toEqual([['Bash'], 'mcp__pmedico__progresso', ['Bash', 'mcp__ai-memory__memory_status']]);
  });
});

describe('terminalFoldKind', () => {
  const bash = (command: string) => terminalFoldKind('Bash', { command });

  it('comando só de busca, leitura ou listagem conta como esse tipo, como no Claude Code', () => {
    expect(bash('rg -n foo src | head -5')).toBe('search');
    expect(bash('cat a.txt | jq .x')).toBe('read');
    expect(bash('ls -la && tree')).toBe('list');
    expect(bash('echo oi; cat a')).toBe('read');
  });

  it('qualquer outro comando é comando de shell', () => {
    expect(bash('cd src && ls')).toBe('shell');
    expect(bash('npm run build')).toBe('shell');
    expect(bash('echo "a | rg"')).toBe('shell');
    expect(terminalFoldKind('Bash', null)).toBe('shell');
    expect(terminalFoldKind('exec_command', { cmd: 'grep x y' })).toBe('search');
    expect(terminalFoldKind('exec_command', { cmd: ['rg', '-n', 'x'] })).toBe('search');
    expect(bash('(cd src && ls)')).toBe('shell');
  });

  it('leitura que grava, apaga ou roda outro comando não dobra', () => {
    for (const cmd of [
      'sort a > b', 'cat x > y', 'cat x >> y', "awk '{print $1}' f > out", 'echo oi > f', 'cat x &> log', 'cat x >&log',
      'cat x >| y', 'cat x | tee y', 'sort -o out in', 'sort -uo out in', 'sort --output=out in',
      'find . -delete', 'find . -exec rm {} +', 'find . -execdir rm {} \\;', 'find . -ok rm {} \\;', 'find . -okdir rm {} \\;',
      'find . -fprint f', 'find . -fprintf f %p', 'find . -fls f',
      'cat $(rm -rf x)', 'cat `rm -rf x`', 'grep "$(rm x)" f', 'diff <(ls a) b', 'cat x | grep y > z',
    ]) expect(bash(cmd), cmd).toBe('shell');
  });

  it('descartar a saída ou juntar stderr não é gravação, e o & do redirecionamento não quebra o comando', () => {
    expect(bash('grep foo f 2>&1 | head')).toBe('search');
    expect(bash('cat x 2>/dev/null')).toBe('read');
    expect(bash('cat x > /dev/null 2>&1')).toBe('read');
    expect(bash('rg x &>/dev/null')).toBe('search');
    expect(bash('cat x >&2')).toBe('read');
    expect(bash("awk '$1 > 5' f")).toBe('read');
    expect(bash("grep '$(x)' f")).toBe('search');
    expect(bash('grep -o foo f | sort')).toBe('search');
    expect(bash('sort -n f')).toBe('read');
  });

  it('nome sem diferenciar maiúsculas, com as ferramentas do Pi', () => {
    expect(terminalFoldKind('read')).toBe('read');
    expect(terminalFoldKind('ls')).toBe('list');
    expect(terminalFoldKind('find')).toBe('search');
  });

  it('MCP dobra; nome sem servidor não', () => {
    expect(terminalFoldKind('mcp__hangar__send')).toBe('mcp');
    expect(terminalFoldKind('mcp__x')).toBeNull();
    expect(terminalFoldKind('Edit')).toBeNull();
  });

  it('MCP de servidor criado por plugin ($.tool.register) não dobra; os outros servidores dobram', () => {
    expect(terminalFoldKind('mcp__pmedico__progresso', null, ['pmedico'])).toBeNull();
    expect(terminalFoldKind('mcp__ai-memory__memory_status', null, ['pmedico'])).toBe('mcp');
    // O conjunto tem o nome cru da ferramenta: o `hangar-` não é tirado na comparação.
    expect(terminalFoldKind('mcp__hangar-computer-control__objetivo', null, ['computer-control'])).toBe('mcp');
    expect(terminalFoldKind('mcp__hangar-computer-control__objetivo', null, ['hangar-computer-control'])).toBeNull();
  });
});

describe('terminalFoldTitle', () => {
  beforeEach(() => overwriteGetLocale(() => 'pt'));
  const tool = (tool_name: string, tool_input: Record<string, unknown> | null = null) => ({ tool_name, tool_input });

  it('ordem e plural do Claude Code, arquivos distintos', () => {
    const tools = [
      tool('Read', { file_path: '/a' }), tool('Read', { file_path: '/a' }), tool('Read', { file_path: '/b' }),
      tool('Grep'), tool('Bash', { command: 'make' }), tool('Bash', { command: 'ls' }),
      tool('mcp__hangar__send'), tool('mcp__hangar-computer-control__objetivo'),
    ];
    expect(terminalFoldTitle(tools, false)).toBe('Buscou 1 padrão, leu 2 arquivos, listou 1 diretório, chamou hangar, computer-control 2 vezes, rodou 1 comando de shell');
  });

  it('leituras sem caminho somam aos arquivos distintos', () => {
    const tools = [tool('Read', { file_path: '/a' }), tool('Bash', { command: 'cat b' }), tool('Bash', { command: 'cat c' })];
    expect(terminalFoldTitle(tools, false)).toBe('Leu 3 arquivos');
  });

  it('rodando vai para o gerúndio com reticências', () => {
    expect(terminalFoldTitle([tool('Bash', { command: 'make' }), tool('Bash', { command: 'make' })], true)).toBe('Rodando 2 comandos de shell…');
  });
});


describe('Code Mode do Claude Code: o REPL é um script', () => {
  const script = { code: 'await $`ls`\nconst x = 1', description: 'Conferir a flag' };
  it('mostra o nome Script e a descrição; sem descrição, a primeira linha do código', () => {
    expect(terminalToolName('REPL')).toBe(m.term_script());
    expect(summarizeToolInput('REPL', script)).toBe('Conferir a flag');
    expect(summarizeToolInput('REPL', { code: script.code })).toBe('await $`ls`');
  });
  it('soma na dobra antes das chamadas de dentro dele e conta como "rodou" nas outras peles', () => {
    expect(terminalFoldKind('REPL', script)).toBe('script');
    expect(familiaTool('REPL')).toBe('rodou');
    const tools = [{ tool_name: 'REPL', tool_input: script }, { tool_name: 'Grep', tool_input: { pattern: 'x' } }, { tool_name: 'REPL', tool_input: script }];
    const esperado = [m.term_dobra_scripts({ n: 2 }), m.term_dobra_buscou_1({ nome: '' })].join(', ');
    expect(terminalFoldTitle(tools, false)).toBe(esperado.charAt(0).toUpperCase() + esperado.slice(1));
  });
});
