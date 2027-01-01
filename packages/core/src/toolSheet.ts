// Leitura do que uma chamada de ferramenta fez, para a folha de detalhe dos apps: que forma ela tem,
// o JSON do resultado organizado, a nota da memória, a última linha útil de um comando e os links de
// uma busca. Só dados: o texto de tela fica com quem desenha.
import { isCodexAgentSpawn } from './activity';
import { folderPathKey } from './api';
import { computeEditDiff } from './editdiff';
import { tildePath } from './privateMemory';
import type { ChatEvent } from './types';

export type ToolSheetKind = 'memory' | 'command' | 'script' | 'edit' | 'read' | 'agent' | 'web' | 'question' | 'other';
export type MemoryVerb = 'save' | 'read' | 'search' | 'forget';

// Claude e o modo código do Codex gravam `mcp__hangar__x`; outros clientes MCP separam por `.` ou `/`.
const HANGAR = /^(?:mcp__)?hangar(?:__|\.|\/)([A-Za-z0-9_]+)$/;
const MEMORY: Record<string, MemoryVerb> = { memory_save: 'save', memory_read: 'read', memory_search: 'search', memory_forget: 'forget' };

/** Nome da ferramenta do MCP do Hangar sem o prefixo (`memory_save`); outra ferramenta, null. */
export function hangarToolName(name: string | null | undefined): string | null {
  return (name && HANGAR.exec(name)?.[1]) || null;
}

export function memoryToolVerb(name: string | null | undefined): MemoryVerb | null {
  const tool = hangarToolName(name);
  return (tool && MEMORY[tool]) || null;
}

// Mesma lista do `current_tool.rs` (hangar-transcript), mais o `write_stdin` do Codex.
const COMMAND = new Set(['bash', 'shell', 'local_shell', 'powershell', 'exec', 'exec_command', 'run_command', 'run_shell_command', 'write_stdin']);
const EDIT = new Set(['edit', 'multiedit', 'write', 'notebookedit', 'apply_patch']);
const AGENT: Record<string, true> = { Agent: true, Task: true };

export function toolSheetKind(name: string | null | undefined): ToolSheetKind {
  if (memoryToolVerb(name)) return 'memory';
  const n = name ?? '';
  const low = n.toLowerCase();
  if (COMMAND.has(low)) return 'command';
  if (n === 'REPL') return 'script';
  if (EDIT.has(low)) return 'edit';
  if (low === 'read' || low === 'notebookread') return 'read';
  if (AGENT[n] || isCodexAgentSpawn(n)) return 'agent';
  if (n === 'WebSearch' || n === 'WebFetch') return 'web';
  if (n === 'AskUserQuestion' || n === 'ask_question') return 'question';
  return 'other';
}

const isRecord = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);

type Block = { type: string; text?: unknown };
const blockText = (blocks: Block[]) => blocks.map((b) => (b.type === 'text' && typeof b.text === 'string' ? b.text : '')).join('');

// Tipos de bloco de conteúdo do MCP: lista de objetos com outro `type` é dado da ferramenta, não embrulho.
const BLOCK_TYPES = new Set(['text', 'image', 'resource', 'resource_link', 'audio']);
const isBlockList = (v: unknown): v is Block[] =>
  Array.isArray(v) && v.every((b) => isRecord(b) && typeof b.type === 'string' && BLOCK_TYPES.has(b.type));
// O estruturado só vence quando traz o que o app lê dele; senão o texto dos blocos, que é o que o agente viu.
const STRUCTURED_KEYS = ['hangar_page', 'note', 'notes', 'deleted'];

/** Embrulho de MCP: a lista de blocos vira o texto deles; o CallToolResult, o estruturado quando traz o que o app
 *  lê, senão o texto dos blocos. Objeto que já tem `hangar_page` no topo e outra forma, null. */
function unwrapMcp(data: unknown): { text: string } | { structured: object } | null {
  if (Array.isArray(data)) return data.length && isBlockList(data) ? { text: blockText(data) } : null;
  if (!isRecord(data) || 'hangar_page' in data || !isBlockList(data.content)) return null;
  const s = data.structuredContent;
  return isRecord(s) && STRUCTURED_KEYS.some((k) => k in s) ? { structured: s } : { text: blockText(data.content) };
}

/** O comando da chamada: texto, ou a lista de argumentos que alguns agentes gravam (`["bash", "-lc", "…"]`). */
export function toolCommand(input: Record<string, unknown>): string {
  const c = input.command;
  if (Array.isArray(c) && c.every((x) => typeof x === 'string')) return c.join(' ');
  return str(c) || str(input.cmd) || str(input.code);
}

/** Texto do resultado de MCP: lista de blocos e CallToolResult viram o texto deles; o resto fica como veio. */
export function toolResultText(result: string | null | undefined): string {
  const raw = result ?? '';
  const t = raw.trimStart();
  if (!t.startsWith('[') && !t.startsWith('{')) return raw;
  try {
    const mcp = unwrapMcp(JSON.parse(t));
    if (mcp && 'text' in mcp) return mcp.text;
  } catch { /* texto que só começa com chave */ }
  return raw;
}

/** O resultado como JSON, desembrulhando blocos de MCP e CallToolResult; texto que não é JSON, undefined. */
export function parseToolJson(result: string | null | undefined): unknown {
  const raw = (result ?? '').trim();
  if (!raw.startsWith('{') && !raw.startsWith('[')) return undefined;
  try {
    const data: unknown = JSON.parse(raw);
    const mcp = unwrapMcp(data);
    if (!mcp) return data;
    return 'text' in mcp ? parseToolJson(mcp.text) : mcp.structured;
  } catch {
    return undefined;
  }
}
const str = (v: unknown) => (typeof v === 'string' ? v : '');

export interface MemorySheetNote {
  id: string;
  title: string;
  body: string;
  kind: string;
  revision: number | null;
  updatedAt: string;
  /** `projeto`, `pessoal` ou `conhecimento`; vazio quando o servidor não disse. */
  layer: string;
  evidence: string;
}
export interface MemoryRelated { id: string; title: string; layer: string }
/** Projeto da nota, como o servidor manda no `project` do resultado (o mesmo id de `/api/memory/places`). */
export interface MemoryToolProject { id: string; label: string }

export type MemoryToolView =
  /** `project` null: nota de outra camada ou servidor que ainda não manda o campo. */
  | { verb: 'save' | 'read'; note: MemorySheetNote; related: MemoryRelated[]; project: MemoryToolProject | null }
  | { verb: 'search'; notes: MemorySheetNote[] }
  | { verb: 'forget'; id: string };

function sheetNote(v: unknown, layer = ''): MemorySheetNote | null {
  if (!isRecord(v) || typeof v.id !== 'string' || typeof v.title !== 'string') return null;
  return {
    id: v.id, title: v.title, body: str(v.body), kind: str(v.kind) || 'note',
    revision: typeof v.revision === 'number' ? v.revision : null, updatedAt: str(v.updated_at),
    layer: str(v.layer) || layer || layerOfId(v.id), evidence: str(v.evidence),
  };
}

/** Camada pelo prefixo do ID qualificado (`pessoal:x`); sem prefixo, a nota é do projeto. */
export function layerOfId(id: string): string {
  const prefix = id.split(':', 1)[0];
  return prefix !== id && (prefix === 'pessoal' || prefix === 'conhecimento') ? prefix : 'projeto';
}

/** O que a chamada de memória devolveu, já lido; resultado de outra forma (erro, texto), null. */
export function memoryToolView(name: string | null | undefined, input: Record<string, unknown> | null | undefined, result: string | null | undefined): MemoryToolView | null {
  const verb = memoryToolVerb(name);
  if (!verb) return null;
  const data = parseToolJson(result);
  if (!isRecord(data)) return null;
  if (verb === 'forget') {
    const id = str(data.id) || str(input?.id);
    return data.deleted === true && id ? { verb, id } : null;
  }
  if (Array.isArray(data.notes)) {
    return { verb: 'search', notes: data.notes.map((n) => sheetNote(n)).filter((n): n is MemorySheetNote => !!n) };
  }
  // A gravação numa camada diz a camada no pedido; a resposta pode trazer o ID sem o prefixo dela.
  const note = sheetNote(data.note, str(input?.layer));
  if (!note || verb === 'search') return null;
  const related = (Array.isArray(data.related) ? data.related : []).flatMap((r): MemoryRelated[] =>
    (isRecord(r) && typeof r.id === 'string' && typeof r.title === 'string' ? [{ id: r.id, title: r.title, layer: str(r.layer) || layerOfId(r.id) }] : []));
  const p = data.project;
  const project = isRecord(p) && typeof p.id === 'string' && p.id && typeof p.label === 'string' ? { id: p.id, label: p.label } : null;
  return { verb: verb === 'save' ? 'save' : 'read', note: project ? { ...note, layer: 'projeto' } : note, related, project };
}

/** `path` relativo a `dir` quando está dentro dela (`''` quando é a própria); fora, null. Compara pelo
 *  `folderPathKey`: no Windows sem caixa e com as duas barras. */
export function insideDir(path: string, dir: string): string | null {
  const base = folderPathKey(dir);
  const key = folderPathKey(path);
  // A raiz Unix vira '' no folderPathKey: tudo que começa por '/' está dentro dela.
  if (!base) return /^\/+$/.test(dir) && path.startsWith('/') ? key.replace(/^\/+/, '') : null;
  if (key === base) return '';
  return key.startsWith(base + '/') ? path.slice(base.length + 1) : null;
}

/** Projeto da Memória a que a pasta da sessão pertence: o caminho igual, senão o mais longo que a contém. */
export function memoryProjectFor<T extends { path?: string }>(projects: readonly T[], cwd: string | null | undefined): T | null {
  if (!cwd) return null;
  let best: T | null = null;
  let size = -1;
  for (const p of projects) {
    const rest = p.path ? insideDir(cwd, p.path) : null;
    if (rest === '') return p;
    const length = rest === null ? -1 : folderPathKey(p.path!).length;
    if (length > size) { best = p; size = length; }
  }
  return best;
}

/** Nota de camada com o ID qualificado, como a página da Memória espera (`pessoal:x`). */
export function qualifiedMemoryId(id: string, layer: string): string {
  return (layer === 'pessoal' || layer === 'conhecimento') && !id.startsWith(`${layer}:`) ? `${layer}:${id}` : id;
}

/** `memory_save` sem erro cujo resultado virou nota: o que conta no "1 memória guardada" do resumo, como no nativo. */
export function isMemorySaved(use: Pick<ChatEvent, 'tool_name' | 'tool_input'>, result: Pick<ChatEvent, 'is_error' | 'result'> | null | undefined): boolean {
  return memoryToolVerb(use.tool_name) === 'save' && !!result && !result.is_error
    && memoryToolView(use.tool_name, use.tool_input, result.result)?.verb === 'save';
}

/** Markdown em texto corrido: sem cerca de código, título, ênfase, link, imagem, marcador de lista nem HTML. */
export function plainMarkdown(markdown: string): string {
  return markdown
    .replace(/```[\s\S]*?(```|$)/g, ' ')
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/<[^>]+>/g, ' ')
    .replace(/^\s{0,3}(#{1,6}\s+|>\s?|[-*+]\s+|\d+[.)]\s+)/gm, '')
    .replace(/(\*\*|__|~~)(.+?)\1/g, '$2')
    .replace(/(^|[^\w*])[*_](?!\s)(.+?)[*_](?=[^\w*]|$)/g, '$1$2')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/\s+/g, ' ')
    .trim();
}

/** Até `max` caracteres, com reticências no corte. */
export const cutText = (text: string, max: number): string => (text.length > max ? `${text.slice(0, max - 1).trimEnd()}…` : text);

/** "Em uma frase": a primeira frase do texto sem markdown, até `max` caracteres (corte com reticências). */
export function firstSentence(markdown: string, max = 200): string {
  const plain = plainMarkdown(markdown);
  const end = /[.!?…](?=\s|$)/.exec(plain);
  const sentence = end ? plain.slice(0, end.index + 1) : plain;
  return cutText(sentence, max);
}

const EXIT = /^Exit code (-?\d+)$/;

/** Última linha com letra ou número na saída, sem o `Exit code N`: o desfecho de um comando. */
export function lastUsefulLine(output: string | null | undefined): string {
  const lines = (output ?? '').split('\n');
  for (let i = lines.length - 1; i >= 0; i--) {
    const line = lines[i].trim();
    if (line && !EXIT.test(line) && /[\p{L}\p{N}]/u.test(line)) return line;
  }
  return '';
}

/** `Exit code N` na primeira linha não vazia do resultado; qualquer outra forma, nada. */
export function exitCode(output: string | null | undefined): number | null {
  const first = (output ?? '').split('\n').find((line) => line.trim())?.trim() ?? '';
  const match = EXIT.exec(first);
  return match ? Number(match[1]) : null;
}

/** A saída sem a linha `Exit code N` do começo, que a folha já mostra na etiqueta. */
export function withoutExitLine(output: string | null | undefined): string {
  const text = output ?? '';
  const lines = text.split('\n');
  const first = lines.findIndex((l) => l.trim());
  return first >= 0 && EXIT.test(lines[first].trim()) ? lines.slice(first + 1).join('\n') : text;
}

/** Caminho em partes para a folha (`mobile › src › x.ts`): relativo a `cwd` quando está dentro dela, senão com `~`. */
export function pathParts(path: string, cwd?: string | null): string[] {
  const rest = cwd ? insideDir(path, cwd) : null;
  const shown = rest ? rest : tildePath(path);
  return shown.split(/[\\/]+/).filter(Boolean);
}

/** Linhas somadas e removidas das edições da chamada. */
export function editCounts(edits: { oldText: string; newText: string }[]): { add: number; del: number } {
  return edits.reduce((acc, e) => {
    const d = computeEditDiff(e.oldText, e.newText);
    return { add: acc.add + d.add, del: acc.del + d.del };
  }, { add: 0, del: 0 });
}

export interface WebLink { title: string; url: string; domain: string }

function domainOf(url: string): string {
  const host = /^[a-z][\w+.-]*:\/\/([^/?#:]+)/i.exec(url)?.[1] ?? '';
  return host.replace(/^www\./, '');
}

/** Links achados no resultado de uma busca: a lista `Links: [...]` do WebSearch, links markdown e endereços soltos. */
export function webLinks(result: string | null | undefined): WebLink[] {
  const text = toolResultText(result);
  const out: WebLink[] = [];
  const seen = new Set<string>();
  const add = (title: string, url: string) => {
    if (!/^https?:\/\//i.test(url) || seen.has(url)) return;
    seen.add(url);
    out.push({ title: title.trim() || domainOf(url), url, domain: domainOf(url) });
  };
  for (const match of text.matchAll(/Links:\s*(\[[\s\S]*?\])\s*(?:\n|$)/g)) {
    try {
      const list: unknown = JSON.parse(match[1]);
      if (Array.isArray(list)) for (const l of list) if (isRecord(l)) add(str(l.title), str(l.url));
    } catch { /* lista cortada: os links soltos abaixo ainda servem */ }
  }
  for (const match of text.matchAll(/\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g)) add(match[1], match[2]);
  for (const match of text.matchAll(/https?:\/\/[^\s)"'<>\]]+/g)) add('', match[0].replace(/[.,;:]+$/, ''));
  return out;
}

/** Relatório do ajudante sem o rodapé técnico (`agentId: …`, `<usage>`). */
export function agentReport(result: string | null | undefined): string {
  return toolResultText(result)
    .replace(/<usage>[\s\S]*?<\/usage>/g, '')
    .replace(/^agentId:.*$/gm, '')
    .trim();
}

export interface QuestionAnswer { question: string; options: string[]; answer: string }

/** Perguntas do AskUserQuestion com a resposta escolhida, lida do `"pergunta"="resposta"` do resultado. */
export function questionAnswers(input: Record<string, unknown> | null | undefined, result: string | null | undefined): QuestionAnswer[] {
  const text = toolResultText(result);
  const answers = new Map<string, string>();
  for (const match of text.matchAll(/"([^"]*)"="([^"]*)"/g)) answers.set(match[1], match[2]);
  const questions = Array.isArray(input?.questions) ? input.questions : [];
  return questions.flatMap((q): QuestionAnswer[] => {
    if (!isRecord(q) || typeof q.question !== 'string') return [];
    const options = (Array.isArray(q.options) ? q.options : []).map((o) => (isRecord(o) ? str(o.label) : str(o))).filter(Boolean);
    return [{ question: q.question, options, answer: answers.get(q.question) ?? '' }];
  });
}

export type JsonEntry =
  | { type: 'field'; key: string; value: string }
  | { type: 'text'; key: string; text: string }
  | { type: 'list'; key: string; items: JsonListItem[] }
  | { type: 'group'; key: string; entries: JsonEntry[] };
/** Linha de uma lista: o objeto dela só se organiza quando ela abre (`jsonItemEntries`). */
export interface JsonListItem { title: string; subtitle: string; openable: boolean; value: unknown; depth: number }

const LONG = 120;
const TITLE_KEYS = ['title', 'name', 'nome', 'label', 'id'];

function scalar(v: unknown): string | null {
  if (v === null) return '—';
  if (typeof v === 'string') return v;
  if (typeof v === 'number' || typeof v === 'boolean') return String(v);
  if (Array.isArray(v) && v.every((x) => x === null || ['string', 'number', 'boolean'].includes(typeof x))) return v.map((x) => scalar(x)).join(', ');
  return null;
}

function listItem(v: unknown, depth: number): JsonListItem {
  if (!isRecord(v)) return { title: scalar(v) ?? JSON.stringify(v), subtitle: '', openable: false, value: v, depth };
  const titleKey = TITLE_KEYS.find((k) => typeof v[k] === 'string' || typeof v[k] === 'number');
  const short = Object.entries(v)
    .filter(([k, x]) => k !== titleKey && (typeof x === 'string' || typeof x === 'number' || typeof x === 'boolean') && String(x).length <= 40)
    .slice(0, 2)
    .map(([, x]) => String(x));
  return { title: titleKey ? String(v[titleKey]) : short[0] ?? '', subtitle: (titleKey ? short : short.slice(1)).join(' · '),
    openable: Object.keys(v).length > 0, value: v, depth };
}

/** O que a linha da lista mostra ao abrir. */
export function jsonItemEntries(item: JsonListItem): JsonEntry[] {
  return item.openable ? jsonEntries(item.value, item.depth + 1) : [];
}

/** JSON organizado: campo simples como "campo valor", texto longo à parte, lista de objetos em linhas e objeto em grupo. */
export function jsonEntries(value: unknown, depth = 0): JsonEntry[] {
  if (!isRecord(value)) {
    if (Array.isArray(value)) return [{ type: 'list', key: '', items: value.map((v) => listItem(v, depth)) }];
    const s = scalar(value);
    return s === null ? [] : [{ type: 'field', key: '', value: s }];
  }
  return Object.entries(value).map(([key, v]): JsonEntry => {
    const s = scalar(v);
    if (s !== null) return typeof v === 'string' && (v.length > LONG || v.includes('\n')) ? { type: 'text', key, text: v } : { type: 'field', key, value: s };
    if (Array.isArray(v)) return { type: 'list', key, items: v.map((x) => listItem(x, depth)) };
    // Fundo demais vira texto: a folha não aninha grupo dentro de grupo sem fim.
    return depth >= 2 ? { type: 'text', key, text: JSON.stringify(v, null, 2) } : { type: 'group', key, entries: jsonEntries(v, depth + 1) };
  });
}
