// Opções de abertura de sessão, as mesmas do backend (model_args.py). Uma cópia só: a folha de
// nova sessão, a orquestração e o app nativo divergiam quando cada um tinha a sua.
import type { ModelOption, ModelOptionsResponse } from './api';
import type { Provider } from './types';

export const SESSION_PROVIDERS: readonly Provider[] = ['claude', 'codex', 'pi', 'kimi', 'omp'];
/** Os que a criação de sessão do Expo (folha e tarefa agendada) oferece; as outras telas seguem com `SESSION_PROVIDERS`. */
export const CREATE_SESSION_PROVIDERS: readonly Provider[] = [...SESSION_PROVIDERS, 'antigravity', 'opencode'];

// Sem entrada para o Kimi de propósito: ele escolhe modelo mas o CLI não tem nível de esforço.
// OMP é o fork do Pi, mesmos níveis.
const PI_LEVELS = ['off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'];
export const EFFORT_LEVELS: Readonly<Record<string, readonly string[]>> = {
  claude: ['low', 'medium', 'high', 'xhigh', 'max'],
  pi: PI_LEVELS,
  omp: PI_LEVELS,
};

/** Níveis de esforço do provider. Os do Codex e do OpenCode são POR MODELO e vêm do provedor; sem modelo
 * escolhido a lista é vazia, porque inventar uma ofereceria nível que o modelo pode não aceitar. O Claude
 * também diz os de cada modelo, mas servidor antigo não os repassa: aí vale a lista fixa, como no "Padrão", que abre o modelo
 * salvo na máquina, não o da linha `default`. */
export function effortLevels(provider: string, models: readonly ModelOption[], model: string): readonly string[] {
  if (provider === 'codex' || provider === 'opencode') return models.find((m) => m.id === model || `${m.provider}/${m.id}` === model)?.efforts ?? [];
  const known = provider === 'claude' ? models.find((m) => m.id === model)?.efforts : undefined;
  return known ?? EFFORT_LEVELS[provider] ?? [];
}

// Do mais contido ao mais livre: a ordem é a própria escala de autonomia.
export const CLAUDE_PERMISSION_MODES = [
  'plan', 'manual', 'auto', 'acceptEdits', 'bypassPermissions', 'dontAsk',
] as const;

// Antigravity com os nomes do Claude (o servidor traduz para o `--mode` do agy). `manual` é o modo que
// pergunta antes de agir, e o agy só o tem sem terminal.
export const ANTIGRAVITY_PERMISSION_MODES = ['plan', 'manual', 'acceptEdits', 'auto', 'bypassPermissions'] as const;

// OpenCode com os nomes do Claude; sem escolha o servidor diz o modo em `accountPermission`.
export const OPENCODE_PERMISSION_MODES = ['plan', 'manual', 'acceptEdits', 'bypassPermissions'] as const;

export const KIMI_PERMISSION_MODES = ['manual', 'yolo', 'auto'] as const;
// A CLI não tem flag manual; a escolha vazia conserva o padrão do próprio Kimi.
export const KIMI_OPEN_PERMISSION_MODES = ['yolo', 'auto'] as const;

// Codex sem terminal: o modo vira sandbox/approval, com os nomes do próprio Codex.
export const CODEX_HEADLESS_PERMISSION_MODES = ['Ask for approval', 'Approve for me', 'Full Access'] as const;

/** Claude, Antigravity, OpenCode e Codex sem terminal escolhem permissão. */
export function permissionModes(provider: string, headless: boolean): readonly string[] {
  if (provider === 'claude') return CLAUDE_PERMISSION_MODES;
  if (provider === 'antigravity') return headless ? ANTIGRAVITY_PERMISSION_MODES : ANTIGRAVITY_PERMISSION_MODES.filter((mode) => mode !== 'manual');
  if (provider === 'opencode') return OPENCODE_PERMISSION_MODES;
  return provider === 'codex' && headless ? CODEX_HEADLESS_PERMISSION_MODES : [];
}

export const hasExecutionMode = (provider: string) => provider === 'claude' || provider === 'codex';

/** Quem escolhe entre com e sem terminal, na criação e na troca dentro da conversa. */
export const canChooseSurface = (provider: string) => provider === 'claude' || provider === 'codex' || provider === 'antigravity'
  || provider === 'opencode';

/** O chat fala com o agente pelo servidor, sem passar por terminal. No OpenCode o terminal é só mais uma janela da conversa. */
export const directChat = (provider: string | null | undefined, headless: boolean | null | undefined) =>
  provider === 'opencode' || !!headless;

const CONTEXT_SUFFIX = '[1m]';
/** Janela de 1M do Claude com motor GPT: o backend lê só o sufixo do `model` (engines.catalog_model). */
export function contextModel(model: string, on: boolean): string {
  const base = model.endsWith(CONTEXT_SUFFIX) ? model.slice(0, -CONTEXT_SUFFIX.length) : model;
  return on ? base + CONTEXT_SUFFIX : base;
}
export const hasContext = (model: string) => model.endsWith(CONTEXT_SUFFIX);

/** Troca de modelo numa sessão de motor: mantém o 1M quando a sessão já está nele e o modelo novo
 * aceita (controls.rs engine_model_choice). */
export function engineModelChoice(res: ModelOptionsResponse, id: string): string {
  const on = res.kind === 'engine' && hasContext(res.current?.model ?? '');
  const accepts = res.models.find((x) => x.id === id)?.supports_fast === true;
  return on && accepts ? contextModel(id, true) : id;
}
