import { describe, expect, it } from 'vitest';
import { rememberEntry, takeEntry } from './conversationList';

describe('rememberEntry / takeEntry', () => {
  it('entrega a entrada uma vez só', () => {
    const e = {
      project: 'p', cwd: '/p', session_id: 'x', mtime: 1, preview: 'msg x', ultima: '', live: false,
      config_dir: null, conta: '', provider: 'claude' as const,
    };
    rememberEntry('s1', e);
    expect(takeEntry('s1', 'p', 'x')).toBe(e);
    expect(takeEntry('s1', 'p', 'x')).toBeUndefined();
  });
});
