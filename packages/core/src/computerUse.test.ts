import { describe, expect, it } from 'vitest';
import { computerClock, computerStepText, computerStopReason, hasComputerSteps, isComputerRun, splitComputerSteps } from './computerUse';

const at = (t: number, extra: object) => ({ t, message: '', ...extra });

describe('Computer Use na conversa', () => {
  it('só as chamadas do Claude às ferramentas de agir têm etapas', () => {
    expect(isComputerRun({ tool_name: 'mcp__hangar-computer-control__objetivo', tool_use_id: 'toolu_1' })).toBe(true);
    expect(isComputerRun({ tool_name: 'mcp__hangar-computer-control__ver_tela', tool_use_id: 'toolu_1' })).toBe(false);
    expect(isComputerRun({ tool_name: 'mcp__hangar-computer-control__objetivo', tool_use_id: 'repl_1' })).toBe(false);
  });

  it('servidor antigo não separa as etapas e fica o cartão comum', () => {
    expect(hasComputerSteps([at(1, {})])).toBe(false);
    expect(hasComputerSteps([at(1, { phase: 'reading' })])).toBe(true);
  });

  it('a última linha só é a de agora enquanto roda', () => {
    const [read, click, type] = [at(1, { phase: 'reading' }), at(2, { action: 'click' }), at(3, { action: 'type' })];
    expect(splitComputerSteps([read, click, type], true)).toEqual({ done: [click], now: type });
    expect(splitComputerSteps([read, click, type], false)).toEqual({ done: [click, type], now: null });
    expect(splitComputerSteps([], true)).toEqual({ done: [], now: null });
  });

  it('lê o motivo da parada em cada formato de resposta', () => {
    expect(computerStopReason('concluído: ok\n1. x', false)).toBeNull();
    expect(computerStopReason('parou: a janela fechou\n1. x', false)).toBe('a janela fechou');
    expect(computerStopReason(JSON.stringify({ result: 'parou: tempo esgotado' }), false)).toBe('tempo esgotado');
    expect(computerStopReason(JSON.stringify({ result: JSON.stringify({ decisao: 'parou', motivo: 'sem ação' }) }), false)).toBe('sem ação');
    expect(computerStopReason(JSON.stringify({ decisao: 'agiu', motivo: null }), false)).toBeNull();
    expect(computerStopReason(JSON.stringify({ decisao: 'parou', motivo: 'decidido, sem agir' }), false)).toBeNull();
    expect(computerStopReason(JSON.stringify({ decisao: 'parou', motivo: "objetivo confirmado (97%) na janela 'X'" }), false)).toBeNull();
    expect(computerStopReason(JSON.stringify({ decisao: 'parou', motivo: 'objetivo confirmado (95%). Leitura: a\nb; falha ao fechar sessão: x' }), false)).toBe('falha ao fechar sessão: x');
    expect(computerStopReason('cancelado\npelo usuário', true)).toBe('cancelado');
  });

  it('separa o alvo do verbo e tem frase inteira quando falta o alvo ou a ação é nova', () => {
    expect(computerStepText(at(1, { action: 'click', target: 'Voltar' })).target).toBe('Voltar');
    const alone = computerStepText(at(1, { action: 'click' }));
    expect(alone.target).toBe('');
    expect(alone.verb).not.toBe(computerStepText(at(1, { action: 'click', target: 'x' })).verb);
    expect(computerStepText(at(1, { action: 'pinch', target: 'x' })).verb).not.toBe('');
  });

  it('mostra o tempo em minutos e segundos', () => {
    expect([computerClock(9), computerClock(64.9), computerClock(-1)]).toEqual(['0:09', '1:04', '0:00']);
  });
});
