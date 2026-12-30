import { describe, expect, it } from 'vitest';
import * as m from './paraglide/messages';
import { handoffBusy, handoffTitle, machineMoveLine, modelDisplay } from './handoff';
import type { SessionHandoff } from './types';

describe('modelDisplay', () => {
  it('lê os modelos como o divisor do T3 Code', () => {
    expect(modelDisplay('claude', 'claude-opus-5-5')).toBe('Opus 5.5');
    expect(modelDisplay('claude', 'opus')).toBe('Opus');
    expect(modelDisplay('claude', 'claude-opus-5-5[1m]')).toBe('Opus 5.5 1M');
    expect(modelDisplay('codex', 'gpt-6.2-sol')).toBe('GPT-6.2-Sol');
    expect(modelDisplay('antigravity', 'gemini-4-neon-high')).toBe('Gemini 4 Neon (High)');
    expect(modelDisplay('kimi', 'kimi-k2.5')).toBe('Kimi-K2.5');
    expect(modelDisplay('opencode', 'openai/gpt-6.2-sol')).toBe('GPT-6.2-Sol');
    expect(modelDisplay('opencode', '')).toBe('OpenCode');
  });

  it('sem modelo mostra o agente', () => {
    expect(modelDisplay('codex', '')).toBe('Codex');
    expect(modelDisplay('claude', null)).toBe('Claude');
    expect(modelDisplay('antigravity', '')).toBe('Antigravity');
    expect(modelDisplay('kimi', null)).toBe('Kimi');
  });
});

describe('handoffTitle', () => {
  const handoff = (state: SessionHandoff['state'], code?: string): SessionHandoff => ({ state, provider: 'codex', account: 'codex:a', code });

  it('distingue espera com a sessão trabalhando, troca em curso e falha', () => {
    const waiting = handoffTitle(handoff('waiting'), 'idle');
    expect(handoffTitle(handoff('waiting'), 'working')).not.toBe(waiting);
    expect(handoffTitle(handoff('running'), 'working')).not.toBe(waiting);
  });

  it('a falha traz o motivo traduzido, ou o código quando ele não tem frase', () => {
    expect(handoffTitle(handoff('failed', 'codigo_sem_frase_xyz'), 'idle')).toContain('codigo_sem_frase_xyz');
    expect(handoffTitle(handoff('failed', 'session_transfer_busy'), 'idle')).not.toContain('session_transfer_busy');
  });
});

describe('machineMoveLine', () => {
  const move = (extra: Partial<SessionHandoff>): SessionHandoff =>
    ({ state: 'running', provider: 'claude', account: '', machine: 'nb', move_id: 'mv1', ...extra });

  it('troca de agente não é mudança de máquina', () => {
    expect(machineMoveLine({ state: 'waiting', provider: 'codex', account: 'codex:a' }, 'Notebook')).toBeNull();
    expect(machineMoveLine(null, 'Notebook')).toBeNull();
  });

  it('cada fase em curso diz a máquina e o que está acontecendo; só a espera do turno cancela', () => {
    const waiting = machineMoveLine(move({ state: 'waiting', move_phase: 'waiting_idle' }), 'Notebook')!;
    expect(waiting).toEqual({ text: m.machine_move_line({ machine: 'Notebook', phase: m.machine_move_phase_waiting() }), tone: 'progress',
      canCancel: true, canBack: false, moveId: 'mv1' });
    const phases = (['checking', 'parked', 'packed', 'sent', 'opening', 'closing_source'] as const)
      .map((p) => machineMoveLine(move({ move_phase: p }), 'Notebook')!);
    expect(phases.every((l) => l.tone === 'progress' && !l.canCancel && l.text.includes('Notebook'))).toBe(true);
    expect(phases[4].text).toBe(m.machine_move_line({ machine: 'Notebook', phase: m.machine_move_phase_opening() }));
  });

  it('o envio mostra quanto vai pela rede', () => {
    expect(machineMoveLine(move({ move_phase: 'sent', package_bytes: 70 * 1024 * 1024 }), 'Notebook')!.text)
      .toBe(m.machine_move_line({ machine: 'Notebook', phase: `${m.machine_move_phase_sending()} 70 MB` }));
  });

  it('a mudança que falhou não impede pedir outra', () => {
    expect(handoffBusy(move({ move_phase: 'sent' }))).toBe(true);
    expect(handoffBusy(move({ state: 'failed', move_phase: 'rolled_back' }))).toBe(false);
    expect(handoffBusy({ state: 'failed', provider: 'codex', account: 'codex:a' })).toBe(true);
    expect(handoffBusy(null)).toBe(false);
  });

  it('destino sem resposta na abertura oferece voltar aqui', () => {
    expect(machineMoveLine(move({ move_phase: 'opening', uncertain: true }), 'Notebook')).toEqual({
      text: m.machine_move_uncertain({ machine: 'Notebook' }), tone: 'uncertain', canCancel: false, canBack: true, moveId: 'mv1' });
  });

  it('a falha diz o motivo e o que não voltou', () => {
    const failed = machineMoveLine(move({ state: 'failed', move_phase: 'rolled_back', code: 'codigo_sem_frase_xyz', not_undone: ['worktree lá', 'branch lá'] }), 'Notebook')!;
    expect(failed.tone).toBe('failed');
    expect(failed.text).toBe(`${m.machine_move_failed({ reason: 'codigo_sem_frase_xyz' })} · ${m.machine_move_not_undone({ items: 'worktree lá, branch lá' })}`);
    expect(machineMoveLine(move({ move_phase: 'failed' }), 'Notebook')!.text).toBe(m.machine_move_failed({ reason: m.machine_move_failed_unknown() }));
  });

  it('código conhecido vira frase própria; sem frase, o código aparece cru', () => {
    const failed = (code: string) => machineMoveLine(move({ state: 'failed', move_phase: 'rolled_back', code }), 'Notebook')!.text;
    expect(failed('machine_move_git_branch_diverged')).toBe(m.machine_move_failed({ reason: m.machine_move_code_git_branch_diverged() }));
    expect(failed('group_move_pending')).toBe(m.machine_move_failed({ reason: m.machine_move_code_group_move_pending() }));
    expect(failed('machine_move_codigo_novo')).toBe(m.machine_move_failed({ reason: 'machine_move_codigo_novo' }));
  });

  it('concluída diz onde a sessão continua', () => {
    expect(machineMoveLine(move({ move_phase: 'complete' }), 'Notebook')).toMatchObject({ tone: 'done', text: m.machine_move_done({ machine: 'Notebook' }) });
  });
});
