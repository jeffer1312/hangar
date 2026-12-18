import { hangarToolName, memoryToolVerb } from '@hangar/core';
import type { IconName } from '../../ui/Icon';
import type { MemoryMarkAction } from '../../ui/MemoryMark';

// Ícone do VERBO da ferramenta: é ele que dá a leitura rápida de uma pilha de cards. Nome
// desconhecido (ferramenta de MCP, provider novo) cai na chave inglesa em vez de sumir.
const MAPA: Record<string, IconName> = {
  Bash: 'Terminal', Read: 'Eye', Edit: 'Pencil', MultiEdit: 'Pencil', Write: 'FilePlus', NotebookEdit: 'Pencil',
  Grep: 'Search', Glob: 'FolderSearch', WebSearch: 'Globe', WebFetch: 'Globe', ToolSearch: 'Puzzle',
  Agent: 'Bot', Task: 'Bot', TaskCreate: 'ListTodo', TaskUpdate: 'ListTodo', AskUserQuestion: 'CircleHelp', ask_question: 'CircleHelp',
  Skill: 'Sparkles', Workflow: 'Workflow', REPL: 'Code', PowerShell: 'Terminal', exec_command: 'Terminal', apply_patch: 'Pencil',
};

export function toolIcon(nome?: string | null): IconName {
  return (nome && MAPA[nome]) || 'Wrench';
}

/**
 * Marca própria no lugar do ícone: cada ação de memória tem a dela (`revision` da nota gravada acima de 1 é atualizar),
 * o resto do MCP do Hangar leva a do Hangar.
 */
export function toolMark(nome?: string | null, revision?: number | null): MemoryMarkAction | 'hangar' | null {
  const verb = memoryToolVerb(nome);
  if (verb === 'save' && (revision ?? 0) > 1) return 'update';
  if (verb) return verb;
  return hangarToolName(nome) ? 'hangar' : null;
}
