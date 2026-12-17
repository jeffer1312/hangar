import { describe, expect, it } from 'vitest';
import {
  agentReport, editCounts, exitCode, firstSentence, hangarToolName, insideDir, isMemorySaved, jsonEntries, jsonItemEntries, lastUsefulLine,
  memoryProjectFor, memoryToolVerb, memoryToolView, parseToolJson, pathParts, qualifiedMemoryId, questionAnswers, toolResultText, toolSheetKind,
  webLinks, withoutExitLine,
} from './toolSheet';

const saved = JSON.stringify({
  note: { id: 'decisoes/cartao', revision: 3, title: 'Cartão discreto', body: 'Chamadas aparecem **amigáveis**. Depois o resto.', kind: 'decision',
    evidence: 'conversa', pinned: false, validity: 'current', updated_at: '2026-12-17T16:21:00Z', links: [], backlinks: [] },
  related: [{ id: 'pessoal:estilo', title: 'Estilo', layer: 'pessoal', link: '../pessoal/estilo.md' }],
});

describe('nomes das ferramentas', () => {
  it('reconhece o MCP do Hangar nas três formas e só ele', () => {
    expect(hangarToolName('mcp__hangar__memory_save')).toBe('memory_save');
    expect(hangarToolName('hangar.memory_save')).toBe('memory_save');
    expect(hangarToolName('hangar/sessions')).toBe('sessions');
    expect(hangarToolName('mcp__hangar-computer-control__objetivo')).toBeNull();
    expect(hangarToolName('Bash')).toBeNull();
    expect(memoryToolVerb('hangar/memory_forget')).toBe('forget');
    expect(memoryToolVerb('mcp__hangar__sessions')).toBeNull();
  });

  it('dá a forma da folha de cada ferramenta', () => {
    expect(toolSheetKind('mcp__hangar__memory_search')).toBe('memory');
    expect(toolSheetKind('Bash')).toBe('command');
    expect(toolSheetKind('exec_command')).toBe('command');
    for (const name of ['shell', 'local_shell', 'run_command', 'run_shell_command']) expect(toolSheetKind(name)).toBe('command');
    expect(toolSheetKind('REPL')).toBe('script');
    expect(toolSheetKind('apply_patch')).toBe('edit');
    expect(toolSheetKind('Read')).toBe('read');
    expect(toolSheetKind('Agent')).toBe('agent');
    expect(toolSheetKind('WebFetch')).toBe('web');
    expect(toolSheetKind('AskUserQuestion')).toBe('question');
    expect(toolSheetKind('mcp__hangar__sessions')).toBe('other');
  });
});

describe('memória', () => {
  it('lê a nota guardada com as ligadas', () => {
    const view = memoryToolView('mcp__hangar__memory_save', {}, saved);
    expect(view).toMatchObject({ verb: 'save', note: { title: 'Cartão discreto', kind: 'decision', revision: 3, layer: 'projeto' },
      related: [{ id: 'pessoal:estilo', title: 'Estilo', layer: 'pessoal' }] });
  });

  it('lê o resultado embrulhado em blocos de MCP', () => {
    const blocks = JSON.stringify([{ type: 'text', text: saved }]);
    expect(memoryToolView('hangar.memory_read', {}, blocks)).toMatchObject({ verb: 'read', note: { id: 'decisoes/cartao' } });
  });

  it('o estruturado vazio do CallToolResult não esconde a nota do texto', () => {
    const call = JSON.stringify({ content: [{ type: 'text', text: saved }], structuredContent: {} });
    expect(memoryToolView('mcp__hangar__memory_save', {}, call)).toMatchObject({ verb: 'save', note: { id: 'decisoes/cartao' } });
  });

  it('lê o projeto da nota quando o servidor manda; sem ele, nada', () => {
    const withProject = JSON.stringify({ ...JSON.parse(saved), project: { id: 'p-1', label: 'hangar' } });
    expect(memoryToolView('mcp__hangar__memory_read', {}, withProject)).toMatchObject({ project: { id: 'p-1', label: 'hangar' }, note: { layer: 'projeto' } });
    expect(memoryToolView('mcp__hangar__memory_read', {}, saved)).toMatchObject({ project: null });
  });

  it('lê a busca e o esquecer', () => {
    const search = JSON.stringify({ notes: [{ id: 'conhecimento:rust/x', revision: 2, title: 'X', body: 'b', kind: 'note', layer: 'conhecimento' }] });
    expect(memoryToolView('mcp__hangar__memory_search', {}, search)).toMatchObject({ verb: 'search', notes: [{ title: 'X', layer: 'conhecimento' }] });
    expect(memoryToolView('mcp__hangar__memory_forget', { id: 'a' }, '{"deleted":true,"id":"a"}')).toEqual({ verb: 'forget', id: 'a' });
    expect(memoryToolView('mcp__hangar__memory_save', {}, 'memory_invalid: argumentos')).toBeNull();
  });

  it('usa a camada do pedido quando a resposta não diz', () => {
    const note = JSON.stringify({ note: { id: 'estilo', title: 'Estilo', body: '' }, related: [] });
    expect(memoryToolView('mcp__hangar__memory_save', { layer: 'pessoal' }, note)).toMatchObject({ note: { layer: 'pessoal' } });
    expect(qualifiedMemoryId('estilo', 'pessoal')).toBe('pessoal:estilo');
    expect(qualifiedMemoryId('pessoal:estilo', 'pessoal')).toBe('pessoal:estilo');
    expect(qualifiedMemoryId('decisoes/x', 'projeto')).toBe('decisoes/x');
  });

  it('acha o projeto da pasta da sessão', () => {
    const projects = [{ id: 'a', path: '/repo' }, { id: 'b', path: '/repo/sub' }, { id: 'c' }];
    expect(memoryProjectFor(projects, '/repo')?.id).toBe('a');
    expect(memoryProjectFor(projects, '/repo/sub/deep')?.id).toBe('b');
    expect(memoryProjectFor(projects, '/repository')).toBeNull();
    expect(memoryProjectFor(projects, null)).toBeNull();
  });

  it('compara pasta do Windows sem caixa e com as duas barras', () => {
    const projects = [{ id: 'w', path: 'C:\\Repo\\' }];
    expect(memoryProjectFor(projects, 'c:/repo/sub')?.id).toBe('w');
    expect(insideDir('C:\\Repo\\src\\x.ts', 'c:/repo')).toBe('src\\x.ts');
    expect(insideDir('/repo', '/repo/')).toBe('');
    expect(insideDir('/repository', '/repo')).toBeNull();
    expect(insideDir('/x', '/')).toBe('x');
    expect(insideDir('/', '/')).toBe('');
    expect(insideDir('x', '/')).toBeNull();
    expect(insideDir('/x', '')).toBeNull();
    expect(memoryProjectFor([{ id: 'raiz', path: '/' }], '/')?.id).toBe('raiz');
    expect(memoryProjectFor([{ id: 'raiz', path: '/' }, { id: 'a', path: '/repo' }], '/repo/x')?.id).toBe('a');
  });

  it('conta só o memory_save sem erro cujo resultado virou nota', () => {
    const use = { tool_name: 'mcp__hangar__memory_save' };
    expect(isMemorySaved(use, { is_error: false, result: saved })).toBe(true);
    expect(isMemorySaved(use, { is_error: false, result: 'memory_invalid: argumentos' })).toBe(false);
    expect(isMemorySaved(use, { is_error: true, result: saved })).toBe(false);
    expect(isMemorySaved(use, null)).toBe(false);
    expect(isMemorySaved({ tool_name: 'mcp__hangar__memory_read' }, { is_error: false, result: saved })).toBe(false);
  });

  it('tira a primeira frase sem markdown', () => {
    expect(firstSentence('## Título\nChamadas **aparecem** `amigáveis` [aqui](http://x). Resto.')).toBe('Título Chamadas aparecem amigáveis aqui.');
    expect(firstSentence('sem ponto final')).toBe('sem ponto final');
    expect(firstSentence('a'.repeat(300), 200)).toHaveLength(200);
  });
});

describe('comando e arquivos', () => {
  it('acha a última linha útil e tira o código de saída', () => {
    expect(lastUsefulLine('Exit code 1\nrunning\ntest result: ok. 28 passed\n\n───\n')).toBe('test result: ok. 28 passed');
    expect(lastUsefulLine('')).toBe('');
    expect(withoutExitLine('Exit code 2\nboom')).toBe('boom');
    expect(withoutExitLine('ok')).toBe('ok');
  });

  it('lê o código de saída só da primeira linha', () => {
    expect(exitCode('Exit code 1\nerro')).toBe(1);
    expect(exitCode('  Exit code 127')).toBe(127);
    expect(exitCode('ok\nExit code 1')).toBeNull();
    expect(exitCode('Exit code')).toBeNull();
  });

  it('parte o caminho relativo à pasta da sessão', () => {
    expect(pathParts('/repo/mobile/src/x.ts', '/repo')).toEqual(['mobile', 'src', 'x.ts']);
    expect(pathParts('/home/ana/y/z.ts')).toEqual(['~', 'y', 'z.ts']);
    expect(pathParts('C:\\Repo\\src\\x.ts', 'c:\\repo')).toEqual(['src', 'x.ts']);
  });

  it('soma linhas das edições', () => {
    expect(editCounts([{ oldText: 'a\nb', newText: 'a\nc\nd' }])).toEqual({ add: 2, del: 1 });
  });
});

describe('web, ajudante e pergunta', () => {
  it('lê os links da busca', () => {
    const result = 'Web search results for query: "x"\n\nLinks: [{"title":"Memory","url":"https://www.openai.com/a"},{"title":"Issue","url":"https://github.com/b"}]\n\nTexto [Outro](https://beyond.design/c).';
    expect(webLinks(result)).toEqual([
      { title: 'Memory', url: 'https://www.openai.com/a', domain: 'openai.com' },
      { title: 'Issue', url: 'https://github.com/b', domain: 'github.com' },
      { title: 'Outro', url: 'https://beyond.design/c', domain: 'beyond.design' },
    ]);
  });

  it('tira o rodapé técnico do relatório', () => {
    expect(agentReport('# Relatório\nTudo certo.\nagentId: abc (para retomar)\n<usage>total_tokens: 3</usage>')).toBe('# Relatório\nTudo certo.');
  });

  it('junta a pergunta com a resposta escolhida', () => {
    const input = { questions: [{ question: 'Qual direção?', options: [{ label: 'Aprovado' }, { label: 'Ajustar' }] }] };
    expect(questionAnswers(input, 'User has answered your questions: "Qual direção?"="Aprovado". You can now continue.'))
      .toEqual([{ question: 'Qual direção?', options: ['Aprovado', 'Ajustar'], answer: 'Aprovado' }]);
  });
});

describe('JSON organizado', () => {
  it('desembrulha CallToolResult e organiza campos, texto longo, listas e grupos', () => {
    const data = { total: 2, ok: true, note: 'x'.repeat(130), sessions: [{ name: 'a', state: 'parada', cwd: '/x' }], meta: { at: '16:24' } };
    const wrapped = JSON.stringify({ content: [{ type: 'text', text: JSON.stringify(data) }] });
    const entries = jsonEntries(parseToolJson(wrapped));
    expect(entries[0]).toEqual({ type: 'field', key: 'total', value: '2' });
    expect(entries[1]).toEqual({ type: 'field', key: 'ok', value: 'true' });
    expect(entries[2]).toMatchObject({ type: 'text', key: 'note' });
    expect(entries[3]).toMatchObject({ type: 'list', key: 'sessions', items: [{ title: 'a', subtitle: 'parada · /x', openable: true }] });
    const item = entries[3].type === 'list' ? entries[3].items[0] : null;
    expect(item && jsonItemEntries(item)).toEqual([
      { type: 'field', key: 'name', value: 'a' }, { type: 'field', key: 'state', value: 'parada' }, { type: 'field', key: 'cwd', value: '/x' },
    ]);
    expect(entries[4]).toEqual({ type: 'group', key: 'meta', entries: [{ type: 'field', key: 'at', value: '16:24' }] });
    expect(parseToolJson('não é json')).toBeUndefined();
  });

  it('desembrulha o MCP com a mesma regra no texto e no JSON', () => {
    const mixed = JSON.stringify([{ type: 'text', text: '{"a":' }, { type: 'image' }, { type: 'text', text: '1}' }]);
    expect(toolResultText(mixed)).toBe('{"a":1}');
    expect(parseToolJson(mixed)).toEqual({ a: 1 });
    // Estruturado sem o que o app lê dele: vale o texto dos blocos.
    const other = JSON.stringify({ content: [{ type: 'text', text: '{"a":2}' }], structuredContent: { b: 2 } });
    expect(parseToolJson(other)).toEqual({ a: 2 });
    expect(toolResultText(other)).toBe('{"a":2}');
    const structured = JSON.stringify({ content: [{ type: 'text', text: 'resumo' }], structuredContent: { deleted: true, id: 'x' } });
    expect(parseToolJson(structured)).toEqual({ deleted: true, id: 'x' });
    expect(toolResultText(structured)).toBe(structured);
  });

  it('lista de objetos com outro type é dado, não blocos de MCP', () => {
    const list = JSON.stringify([{ type: 'decision', id: 'a' }, { type: 'note', id: 'b' }]);
    expect(parseToolJson(list)).toEqual([{ type: 'decision', id: 'a' }, { type: 'note', id: 'b' }]);
    expect(toolResultText(list)).toBe(list);
  });
});
