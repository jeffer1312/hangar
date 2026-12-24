import type { ChatEvent, CurrentTool, ToolFamily } from './types';

// A ferramenta em uso, reduzida a família, nome e um alvo curto e seguro. A mesma regra de
// `crates/hangar-api/src/current_tool.rs`, conferida pelos casos de `currentTool.fixtures.json`.

const MAX_TARGET = 48;
const MAX_NAME = 64;

const FAMILIES: [ToolFamily, string[]][] = [
  // O script do Claude e a espera por ele: o nome interno não diz nada a quem lê.
  ['run', ['bash', 'shell', 'exec', 'exec_command', 'run_command', 'local_shell', 'powershell', 'run_shell_command', 'repl', 'poll']],
  ['read', ['read', 'readfile', 'read_file', 'view_file', 'notebookread']],
  ['edit', ['edit', 'multiedit', 'notebookedit', 'strreplacefile', 'str_replace_file', 'apply_patch', 'edit_file',
    'replace_file_content', 'multi_replace_file_content']],
  ['create', ['write', 'writefile', 'write_file', 'write_to_file', 'create_file']],
  ['search', ['grep', 'glob', 'find', 'ls', 'list_dir', 'find_by_name', 'grep_search']],
  ['web', ['webfetch', 'web_fetch', 'fetchurl', 'fetch', 'read_url_content', 'websearch', 'web_search', 'searchweb', 'search_web']],
  ['agent', ['agent', 'task', 'invoke_subagent']],
];
const FAMILY_OF = new Map(FAMILIES.flatMap(([family, names]) => names.map((name) => [name, family] as const)));

// CLIs cuja segunda palavra é um subcomando; nas outras ela costuma ser dado (texto, arquivo, host) e fica de fora.
const WITH_SUBCOMMAND = new Set(['git', 'cargo', 'cargo-pinned', 'npm', 'pnpm', 'yarn', 'npx', 'docker', 'kubectl', 'gh', 'glab', 'systemctl',
  'make', 'uv', 'go']);
const SHELL_SETUP = new Set(['export', 'cd', 'pushd', 'popd', 'unset', 'set']);

type Input = Record<string, unknown>;
const token = (s: string) => /^[A-Za-z0-9._:-]+$/.test(s);
const lastPart = (path: string) => path.replace(/[/\\]+$/, '').split(/[/\\]/).at(-1) ?? '';

/** Sem caractere de controle nem `=`, cortado no teto; vazio vira nada. */
function clean(s: string | null, max: number): string | null {
  if (!s || s.includes('=') || /\p{Cc}/u.test(s)) return null;
  return [...s.trim()].slice(0, max).join('') || null;
}

function text(input: Input, keys: string[]): string | null {
  for (const key of keys) {
    const value = input[key];
    if (typeof value === 'string') return value.trim() || null;
  }
  return null;
}

/** O comando como texto; o Codex às vezes manda a lista do `execve` (`["bash", "-lc", "…"]`). */
function command(input: Input): string | null {
  const value = input.command ?? input.cmd;
  if (typeof value === 'string') return value;
  if (!Array.isArray(value)) return null;
  const parts = value.filter((part): part is string => typeof part === 'string');
  return parts.length > 2 && (parts[1] === '-c' || parts[1] === '-lc') ? parts[2] : parts.join(' ');
}

/** O programa sem o caminho, com o subcomando nas CLIs que têm um. Atribuições e `export`/`cd` à frente não contam. */
function program(line: string): string | null {
  for (const segment of line.split(/[&|;\n]/)) {
    const words = segment.split(/\s+/).map((w) => w.replace(/^[({]+/, '').replace(/^["']+|["']+$/g, '')).filter(Boolean);
    while (words.length && /^[A-Za-z0-9_]+=/.test(words[0])) words.shift();
    const [first, second] = words;
    if (!first || SHELL_SETUP.has(first)) continue;
    const base = lastPart(first);
    if (!token(base)) return null;
    return WITH_SUBCOMMAND.has(base) && second && token(second) && !second.startsWith('-') ? `${base} ${second}` : base;
  }
  return null;
}

function fileName(input: Input): string | null {
  // O patch do Codex traz a lista dos arquivos: vale o primeiro.
  const listed = Array.isArray(input.file_path) && typeof input.file_path[0] === 'string' ? input.file_path[0] : null;
  const path = listed ?? text(input, ['file_path', 'notebook_path', 'path', 'filePath']);
  return path ? lastPart(path) || null : null;
}

/** Só o host: caminho, query, porta e credencial ficam de fora. */
function host(url: string): string | null {
  const rest = url.includes('://') ? url.slice(url.indexOf('://') + 3) : url;
  const name = rest.split(/[/?#]/)[0].split('@').at(-1)?.split(':')[0] ?? '';
  return /^[A-Za-z0-9.-]+$/.test(name) ? name.toLowerCase() : null;
}

export function currentTool(name: string, input: Input | null | undefined): CurrentTool {
  const lower = name.toLowerCase();
  const family: ToolFamily = lower.startsWith('mcp__') ? 'mcp' : FAMILY_OF.get(lower) ?? 'other';
  const mcp = /^mcp__(.+?)__(.+)$/s.exec(name);
  const args = input ?? {};
  let target: string | null = null;
  if (family === 'run') target = program(command(args) ?? '');
  else if (family === 'read' || family === 'edit' || family === 'create') target = fileName(args);
  else if (family === 'web') target = host(text(args, ['url']) ?? '');
  else if (family === 'agent') {
    const type = text(args, ['subagent_type']);
    target = type && token(type) ? type : null;
  }
  return { family, name: clean(mcp ? `${mcp[1]} · ${mcp[2]}` : name, MAX_NAME) ?? 'tool', target: clean(target, MAX_TARGET) };
}

/** A última chamada do turno atual sem o resultado dela. A de antes da última mensagem é de outra vida (sessão morta no
 *  meio e reaberta), e a mensagem na fila ou barrada por um hook não começou turno nenhum. */
export function pendingTool(events: readonly ChatEvent[]): CurrentTool | null {
  const answered = new Set<string>();
  for (let i = events.length - 1; i >= 0; i--) {
    const ev = events[i];
    if (ev.kind === 'user_msg' && !ev.id.startsWith('queued-') && !ev.id.startsWith('held:')) return null;
    if (!ev.tool_use_id) continue;
    if (ev.kind === 'tool_result') answered.add(ev.tool_use_id);
    else if (ev.kind === 'tool_use' && !answered.has(ev.tool_use_id)) return ev.tool_name ? currentTool(ev.tool_name, ev.tool_input) : null;
  }
  return null;
}
