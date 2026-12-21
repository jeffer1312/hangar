import { describe, expect, it } from 'vitest';
import { CALL_STILL, NUMBER_STILL, callFrame, numberFrame } from './agentNumberScript';

describe('numero-de-agente', () => {
  it('escolhe a aba do agente e depois conta a aprovação', () => {
    expect(numberFrame(0.5)).toEqual({ agent: false, approved: false });
    expect(numberFrame(1.5)).toEqual({ agent: true, approved: false });
    expect(numberFrame(3.9)).toEqual({ agent: true, approved: false });
    expect(numberFrame(4.1)).toEqual({ agent: true, approved: true });
  });

  it('parada mostra o agente com a aprovação contada', () => {
    expect(numberFrame(NUMBER_STILL)).toEqual({ agent: true, approved: true });
  });
});

describe('ligacao-do-assistente', () => {
  it('a voz passa a Codex e depois o urgente liga', () => {
    expect(callFrame(0.5)).toEqual({ voice: 'gemini', urgent: false });
    expect(callFrame(1.7)).toEqual({ voice: 'codex', urgent: false });
    expect(callFrame(3.3)).toEqual({ voice: 'codex', urgent: false });
    expect(callFrame(3.5)).toEqual({ voice: 'codex', urgent: true });
  });

  it('parada mostra Codex com o urgente ligado', () => {
    expect(callFrame(CALL_STILL)).toEqual({ voice: 'codex', urgent: true });
  });
});
