import { describe, it, expect } from 'vitest';
import { toolIcon, toolMark } from './toolIcon';

describe('toolIcon', () => {
  it('mapeia as ferramentas conhecidas e cai em Wrench', () => {
    expect(toolIcon('Bash')).toBe('Terminal');
    expect(toolIcon('Read')).toBe('Eye');
    expect(toolIcon('Edit')).toBe('Pencil');
    expect(toolIcon('Write')).toBe('FilePlus');
    expect(toolIcon('Grep')).toBe('Search');
    expect(toolIcon('WebSearch')).toBe('Globe');
    expect(toolIcon('Agent')).toBe('Bot');
    expect(toolIcon('Qualquer')).toBe('Wrench');
    expect(toolIcon(null)).toBe('Wrench');
  });

  it('cada ação de memória tem a marca dela e o resto do MCP do Hangar leva a do Hangar', () => {
    expect(toolMark('mcp__hangar__memory_save')).toBe('save');
    expect(toolMark('mcp__hangar__memory_save', 1)).toBe('save');
    expect(toolMark('mcp__hangar__memory_save', 3)).toBe('update');
    expect(toolMark('mcp__hangar__memory_read', 3)).toBe('read');
    expect(toolMark('hangar.memory_search')).toBe('search');
    expect(toolMark('mcp__hangar__memory_forget')).toBe('forget');
    expect(toolMark('hangar/sessions')).toBe('hangar');
    expect(toolMark('mcp__hangar-computer-control__objetivo')).toBeNull();
    expect(toolMark('Bash')).toBeNull();
  });
});
