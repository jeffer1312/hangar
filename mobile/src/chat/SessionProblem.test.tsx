// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

import { autoContinueCappedLabel, listOnlyProblem, SessionProblem, showsSessionProblem } from './SessionProblem';

async function texto(problem: string, detail: string | null = null) {
  const container = document.createElement('div');
  const root = createRoot(container);
  await act(async () => root.render(createElement(SessionProblem, { problem, detail })));
  const out = container.textContent;
  act(() => root.unmount());
  return out;
}

describe('SessionProblem', () => {
  it('traduz os códigos do estado do Rust', async () => {
    expect(await texto('state_facts_unavailable')).toBe(m.problema_state_facts_unavailable());
    expect(await texto('permission_observe_failed')).toBe(m.problema_permission_observe_failed());
    expect(await texto('limit_switch_no_room')).toBe(m.problema_limit_switch_no_room());
    expect(await texto('limit_switch_failed')).toBe(m.problema_limit_switch_failed());
    expect(await texto('limit_switch_no_target')).toBe(m.problema_limit_switch_no_target());
    expect(await texto('limit_switch_login_lost')).toBe(m.problema_limit_switch_login_lost());
  });

  it('troca de conta barrada pelo teto do continuar sozinho diz o teto, nunca o código cru', async () => {
    expect(await texto('limit_switch_failed', 'auto_continue_capped')).toBe(m.problema_auto_continue_capped());
    expect(await texto('limit_switch_failed', 'auto_continue_capped:hourly')).toBe(m.problema_auto_continue_capped_hourly());
    expect(await texto('limit_switch_failed', 'auto_continue_capped:once')).toBe(m.problema_auto_continue_capped_once());
    // Teto sem frase própria fica com a geral.
    expect(await texto('limit_switch_failed', 'auto_continue_capped:server_5xx')).toBe(m.problema_auto_continue_capped());
    // Outra falha da troca segue com a frase da troca.
    expect(await texto('limit_switch_failed', 'reopen_failed')).toBe(m.problema_limit_switch_failed());
    expect(autoContinueCappedLabel('auto_continue_cappedx')).toBeNull();
    expect(autoContinueCappedLabel('erro_envio_falhou')).toBeNull();
  });

  it('sessão de terminal derrubada pelo sistema tem frase própria', async () => {
    expect(await texto('terminal_out_of_memory')).toBe(m.problema_terminal_out_of_memory());
    expect(await texto('terminal_died')).toBe(m.problema_terminal_died());
  });

  it.each([
    ['opencode_missing', m.opencode_missing], ['opencode_old_version', m.opencode_old_version],
    ['opencode_service_failed', m.opencode_service_failed], ['opencode_service_refused', m.opencode_service_refused],
    ['opencode_service_old', m.opencode_service_old], ['opencode_service_in_session', m.opencode_service_in_session],
    ['opencode_conversation_gone', m.opencode_conversation_gone], ['opencode_conversation_failed', m.opencode_conversation_failed],
    ['opencode_chat_behind', m.opencode_chat_behind],
  ])('OpenCode fora do ar diz o motivo: %s', async (code, phrase) => {
    expect(await texto(code)).toBe(phrase());
  });

  it('falha do serviço do OpenCode mostra também o motivo que ele deu', async () => {
    expect(await texto('opencode_service_failed', 'porta recusada')).toContain('porta recusada');
  });

  it('registro da troca de conversa ilegível vem da lista e tem frase própria', async () => {
    expect(await texto('transfer_record_unreadable')).toBe(m.problema_transfer_record_unreadable());
    expect(listOnlyProblem('transfer_record_unreadable')).toBe('transfer_record_unreadable');
    expect(listOnlyProblem('terminal_died')).toBeNull();
    expect(listOnlyProblem(null)).toBeNull();
  });

  it('mensagem presa sem entrega tem frase própria, não a de código desconhecido', async () => {
    const out = await texto('headless_delivery_stalled');
    expect(out).toBe(m.problema_headless_delivery_stalled());
    expect(out).not.toBe(m.session_problem_unknown());
  });

  it('com o painel "Na fila" à mostra, a entrega parada fica só nele; os outros problemas continuam aqui', () => {
    expect(showsSessionProblem('headless_delivery_stalled', true)).toBe(false);
    expect(showsSessionProblem('headless_delivery_stalled', false)).toBe(true);
    expect(showsSessionProblem('headless_turno_erro', true)).toBe(true);
    expect(showsSessionProblem(null, false)).toBe(false);
  });
});
