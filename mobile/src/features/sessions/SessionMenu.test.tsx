// @vitest-environment happy-dom
import { act, createElement, type ComponentProps, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AggSession } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const native = vi.hoisted(() => ({ dismissed: null as (() => void) | null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ open, onDismiss, children }: { open?: boolean; onDismiss?: () => void; children: ReactNode }) => {
  native.dismissed = () => onDismiss?.();
  return open ? createElement('div', null, children) : null;
} }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('./SessionAvatar', () => ({ SessionAvatar: () => null }));

import { SessionMenu } from './SessionMenu';

type Props = ComponentProps<typeof SessionMenu>;
const session: AggSession = { serverId: 's1', serverLabel: 'notebook', serverColor: '#999', name: 'api', provider: 'claude', state: 'working', tracked: true, cwd: '/repo', last_activity: 1 };
let container: HTMLDivElement;
let root: Root;
let props: Props;
const draw = (extra: Partial<Props> = {}) => {
  props = { ...props, ...extra };
  return act(async () => root.render(createElement(SessionMenu, props)));
};
const byLabel = (label: string) => container.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`);
const tap = (label: string) => act(async () => byLabel(label)!.click());
const settle = () => act(async () => native.dismissed!());

beforeEach(() => {
  container = document.createElement('div');
  root = createRoot(container);
  props = { session, open: true, onClose: vi.fn(() => { void draw({ open: false }); }), onDismissed: vi.fn() };
});
afterEach(() => act(() => root.unmount()));

describe('SessionMenu', () => {
  it('ação que abre outra tela só acontece depois que a folha saiu, e uma vez', async () => {
    const onRenomear = vi.fn();
    await draw({ onRenomear });
    await tap(m.sessao_renomear());
    expect(props.onClose).toHaveBeenCalledOnce();
    expect(onRenomear).not.toHaveBeenCalled();
    await settle();
    expect(props.onDismissed).toHaveBeenCalledOnce();
    expect(onRenomear).toHaveBeenCalledExactlyOnceWith(session);
    await settle();
    expect(onRenomear).toHaveBeenCalledOnce();
  });

  it('as setas movem sem fechar, e na ponta a seta não age', async () => {
    const onMove = vi.fn();
    await draw({ onMove, canMoveUp: true, canMoveDown: false, place: { index: 4, total: 4 } });
    expect(byLabel(m.session_menu_position_of({ n: '4', total: 4 }))).not.toBeNull();
    await tap(m.mobile_session_move_up());
    expect(onMove).toHaveBeenCalledExactlyOnceWith(session, -1);
    expect(props.onClose).not.toHaveBeenCalled();
    expect(byLabel(m.mobile_session_move_down())!.disabled).toBe(true);
    await draw({ place: { index: 3, total: 4 }, canMoveDown: true });
    expect(byLabel(m.session_menu_position_of({ n: '3', total: 4 }))).not.toBeNull();
  });

  it('continuar sozinho acende no toque e volta quando o servidor recusa', async () => {
    let answer!: (ok: boolean) => void;
    const onAutoContinue = vi.fn(() => new Promise<boolean>((resolve) => { answer = resolve; }));
    await draw({ session: { ...session, auto_continue_off: true }, onAutoContinue });
    const state = () => byLabel(m.auto_continue_toggle())!.getAttribute('aria-checked');
    expect(state()).toBe('false');
    await tap(m.auto_continue_toggle());
    expect(onAutoContinue).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ name: 'api' }), true);
    expect(state()).toBe('true');
    expect(props.onClose).not.toHaveBeenCalled();
    await act(async () => answer(false));
    expect(state()).toBe('false');
  });

  it('ligar e logo desligar: o interruptor fica na última escolha enquanto a lista mostra a primeira', async () => {
    const answers: ((ok: boolean) => void)[] = [];
    const onAutoContinue = vi.fn(() => new Promise<boolean>((resolve) => { answers.push(resolve); }));
    const state = () => byLabel(m.auto_continue_toggle())!.getAttribute('aria-checked');
    await draw({ session: { ...session, auto_continue_off: true }, onAutoContinue });
    await tap(m.auto_continue_toggle());
    await tap(m.auto_continue_toggle());
    await draw({ session: { ...session, auto_continue_off: false } });
    expect(state()).toBe('false');
    await act(async () => answers[0](false));
    expect(state()).toBe('false');
    await act(async () => answers[1](true));
    await draw({ session: { ...session, auto_continue_off: true } });
    // Confirmada, a mudança feita em outro aparelho volta a aparecer.
    await draw({ session: { ...session, auto_continue_off: false } });
    expect(state()).toBe('true');
  });

  it('ação que deixou de valer enquanto a folha saía não age', async () => {
    const onHidden = vi.fn();
    await draw({ onHidden });
    await tap(m.session_hide_from_list());
    await draw({ session: { ...session, state: 'awaiting_input' } });
    await settle();
    expect(onHidden).not.toHaveBeenCalled();
  });

  it('Parear leva a uma tela de dentro com o par a desfazer, e o voltar não fecha a folha', async () => {
    const onPair = vi.fn();
    const pair = { alias: 'casa', owner: 'Ana', session: 'web', address: 'https://x.ts.net:8443', level: 'view' as const, pending: false };
    await draw({ session: { ...session, pair_externals: [pair] }, onPair });
    expect(byLabel(m.native_par_convidar())).toBeNull();
    await tap(m.company_share_tab_pair());
    expect(byLabel(m.native_par_convidar())).not.toBeNull();
    await tap(m.comum_voltar());
    expect(byLabel(m.native_par_convidar())).toBeNull();
    expect(props.onClose).not.toHaveBeenCalled();
    await tap(m.company_share_tab_pair());
    await tap(m.pair_undo_own({ dono: 'Ana' }));
    await settle();
    expect(onPair).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ name: 'api' }), { kind: 'undo', pair });
  });

  it('fechar pede confirmação na própria folha e cancelar volta ao menu', async () => {
    const onExcluir = vi.fn();
    await draw({ onExcluir });
    await tap(m.native_keyboard_close_session());
    expect(container.textContent).toContain(m.session_menu_close_working({ name: 'api' }));
    await tap(m.comum_cancelar());
    expect(byLabel(m.native_keyboard_close_session())).not.toBeNull();
    await tap(m.native_keyboard_close_session());
    await tap(m.sessao_excluir_curto());
    expect(onExcluir).not.toHaveBeenCalled();
    await settle();
    expect(onExcluir).toHaveBeenCalledExactlyOnceWith(session, []);
  });

  const kids = ['web', 'docs'].map((name): AggSession => ({ ...session, name, linked_by: 'api' }));
  it.each([
    ['só ela', () => m.session_close_only_this(), []],
    ['com elas', () => m.session_close_with_children({ n: 2 }), kids],
  ] as const)('com filhas abertas, fechar pergunta por elas (%s) e não leva a que nasce depois', async (_case, label, closed) => {
    const onExcluir = vi.fn();
    await draw({ onExcluir, kids });
    await tap(m.native_keyboard_close_session());
    expect(container.textContent).toContain(m.session_close_children_question({ name: 'api', n: 2 }));
    await tap(label());
    await draw({ kids: [...kids, { ...session, name: 'nova', linked_by: 'api' }] });
    await settle();
    expect(onExcluir).toHaveBeenCalledExactlyOnceWith(session, closed);
  });

  it('sessão esperando você: ocultar fica desligado e o menu diz por quê', async () => {
    await draw({ session: { ...session, state: 'awaiting_input' }, onHidden: vi.fn() });
    expect(byLabel(m.session_hide_from_list())!.disabled).toBe(true);
    expect(container.textContent).toContain(m.session_menu_hide_waiting());
  });

  it('servidor de convite só deixa de acompanhar, sem tela de confirmação de fechar', async () => {
    const onExcluir = vi.fn();
    const guest = { ...session, serverInvite: true };
    await draw({ session: guest, onExcluir });
    expect(byLabel(m.native_keyboard_close_session())).toBeNull();
    await tap(m.convite_parar());
    await settle();
    expect(onExcluir).toHaveBeenCalledExactlyOnceWith(guest);
  });
});
