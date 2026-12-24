import { describe, expect, it } from 'vitest';
import { compactLimitEditable, compactPoint, idleNeverRuns } from './compactLimit';

describe('limite do autocompact', () => {
  it('a janela do modelo corta o ponto em que o Claude compacta', () => {
    expect(compactPoint(600, 1000)).toBe(567);
    expect(compactPoint(600, 200)).toBe(167);
    expect(compactPoint(600)).toBe(567);
    expect(compactPoint(100, 20)).toBe(0);
  });

  it('o mínimo da conversa parada só conflita quando o limite chega antes', () => {
    expect(idleNeverRuns(600, 600)).toBe(true);
    expect(idleNeverRuns(300, 600)).toBe(false);
    expect(idleNeverRuns(600, null)).toBe(false);
  });

  it('motor, outro agente e sessão de outra pessoa não mudam o limite daqui', () => {
    expect(compactLimitEditable({ provider: 'claude' })).toBe(true);
    expect(compactLimitEditable({ provider: 'claude', engine: 'deepseek' })).toBe(false);
    expect(compactLimitEditable({ provider: 'codex' })).toBe(false);
    expect(compactLimitEditable({ provider: 'claude', guest_kind: 'pair' })).toBe(false);
    expect(compactLimitEditable({ provider: 'claude', owner: 'ana' })).toBe(false);
  });
});
