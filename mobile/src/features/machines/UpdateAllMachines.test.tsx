// @vitest-environment happy-dom
import React, { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const mocks = vi.hoisted(() => ({ updateAll: vi.fn(), prepare: vi.fn(), arrived: vi.fn(), seen: vi.fn(), notification: vi.fn(), push: vi.fn(), confirm: true,
  accept: undefined as Record<string, unknown> | undefined, store: new Map<string, string>() }));
// A folha "Atualizar?" é rota: abrir responde na hora com a escolha do teste.
vi.mock('expo-router', async () => {
  const pending = await import('../updates/pending');
  return { useRouter: () => ({ push: (href: unknown) => {
    mocks.push(href);
    if (href === '/update-confirm') pending.currentConfirmRequest()?.resolve(mocks.confirm, mocks.accept as never);
  } }) };
});
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({
  getString: (k: string) => mocks.store.get(k), set: (k: string, v: string) => { mocks.store.set(k, v); }, remove: (k: string) => { mocks.store.delete(k); },
}) }));
vi.mock('../../stores/servers', () => ({ useServers: (select: (state: { activeId: string | null }) => unknown) => select({ activeId: 'b' }) }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), updateAll: mocks.updateAll,
  prepareUpdateAll: (servers: Server[], opts: unknown) => mocks.prepare(servers, opts), getArrivedNews: (server: Server) => mocks.arrived(server),
  markArrivedSeen: (server: Server, device: string, through: number) => mocks.seen(server, device, through) }));
vi.mock('react-native', async (original) => ({ ...await original<typeof import('react-native')>(), Platform: { OS: 'ios' } }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: React.ReactNode }) => <div>{children}</div> }));
vi.mock('expo-haptics', async (original) => ({ ...await original<typeof import('expo-haptics')>(), notificationAsync: mocks.notification }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: React.ReactNode }) => children }));
import { UpdateAllMachines } from './UpdateAllMachines';
import * as m from '@hangar/core/src/paraglide/messages';
import type { Server, UpdateAllResult, UpdateAllState } from '@hangar/core';

const first = { id: 'a', label: 'fixture-first', baseUrl: 'https://first.test', token: 'fixture-token' };
const second = { ...first, id: 'b', label: 'fixture-second', baseUrl: 'https://second.test' };
let root: Root;
let el: HTMLDivElement;
const render = (servers: Server[] = [first, second]) => act(async () => root.render(<UpdateAllMachines servers={servers} />));
async function click(label: string) {
  const button = [...el.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === label);
  expect(button, label).toBeTruthy();
  await act(async () => button!.click());
}
beforeEach(() => {
  mocks.updateAll.mockReset(); mocks.notification.mockReset(); mocks.notification.mockResolvedValue(undefined);
  mocks.push.mockReset(); mocks.confirm = true; mocks.accept = undefined; mocks.store.clear();
  mocks.prepare.mockReset();
  mocks.arrived.mockReset(); mocks.arrived.mockResolvedValue(null);
  mocks.seen.mockReset(); mocks.seen.mockResolvedValue({ through: 0 });
  mocks.prepare.mockImplementation(async (servers: Server[]) => ({ run: servers.map((server) => ({ server, notes: null })), failed: [], offline: [] }));
  el = document.createElement('div'); document.body.appendChild(el); root = createRoot(el);
});
afterEach(async () => { await act(async () => root.unmount()); el.remove(); });

describe('atualizar todas as máquinas', () => {
  it('só oferece a ação com duas máquinas próprias, ligadas e permanentes; não monta a folha antes de abrir', async () => {
    await render([first, { ...second, disabled: true }, { ...second, id: 'invite', invite: true }, { ...second, id: 'temporary', ephemeral: true }]);
    expect(el.querySelector('button')).toBeNull();
    await render([first, second]);
    expect(el.querySelector('button')?.getAttribute('aria-label')).toBe(m.update_all_button({ n: '2' }));
    expect(el.textContent).not.toContain(first.label);
    expect(mocks.updateAll).not.toHaveBeenCalled();
  });

  it('abre, acompanha a rodada sem duplicar ao reabrir e só exibe representantes publicados pelo core', async () => {
    let publish!: (id: string, state: UpdateAllState) => void;
    let finish!: (results: UpdateAllResult[]) => void;
    mocks.updateAll.mockImplementation((_servers, onChange) => {
      publish = onChange;
      return new Promise<UpdateAllResult[]>((resolve) => { finish = resolve; });
    });
    const duplicate = { ...first, id: 'duplicate', label: 'fixture-duplicate' };
    // A identidade antes da folha tira o endereço repetido; a rodada recebe só os representantes.
    const prepared = { run: [first, second].map((server) => ({ server, notes: null })), failed: [], offline: [] };
    mocks.prepare.mockResolvedValue(prepared);
    await render([first, second, duplicate]);
    await click(m.update_all_button({ n: '3' }));
    expect(el.textContent).toContain(m.update_all_checking());
    expect(mocks.updateAll).toHaveBeenCalledWith([first, second], expect.any(Function), { accept: {}, prepared });
    await act(async () => {
      publish(first.id, { status: 'rodando', state: { fase: 'rodando', texto: 'fixture-progress', passo: 2, total: 9 }, warnings: [] });
      publish(second.id, { status: 'fora_do_ar', warnings: [] });
    });
    expect(el.textContent).toContain(first.label);
    expect(el.textContent).toContain(m.update_all_running({ texto: 'fixture-progress', passo: '2', total: '9' }));
    expect(el.textContent).toContain(m.update_all_offline());
    expect(el.textContent).not.toContain(duplicate.label);
    await click(m.sessao_fechar());
    expect(el.textContent).not.toContain(first.label);
    // Durante a rodada o botão conta as máquinas dela, já sem o endereço repetido.
    await click(m.update_all_button({ n: '2' }));
    expect(mocks.updateAll).toHaveBeenCalledTimes(1);
    await act(async () => {
      const state: UpdateAllState = { status: 'atualizado_manual', warnings: ['fixture-warning'] };
      publish(first.id, state);
      finish([{ server: first, state }, { server: second, state: { status: 'fora_do_ar', warnings: [] } }]);
    });
    expect(el.textContent).toContain(m.update_all_updated_manual());
    expect(el.textContent).toContain(m.update_all_warnings());
    expect(el.textContent).toContain('fixture-warning');
    expect(mocks.notification).toHaveBeenCalledWith('error');
  });

  it('sair da tela no meio da rodada não abre outra ao voltar e mostra a que segue', async () => {
    let publish!: (id: string, state: UpdateAllState) => void;
    let finish!: (results: UpdateAllResult[]) => void;
    mocks.updateAll.mockImplementation((_servers, onChange) => {
      publish = onChange;
      return new Promise<UpdateAllResult[]>((resolve) => { finish = resolve; });
    });
    await render();
    await click(m.update_all_button({ n: '2' }));
    await act(async () => root.unmount());
    root = createRoot(el);
    await render();
    await act(async () => publish(first.id, { status: 'esperando', warnings: [] }));
    await click(m.update_all_button({ n: '2' }));
    expect(mocks.updateAll).toHaveBeenCalledTimes(1);
    expect(el.textContent).toContain(first.label);
    expect(el.textContent).toContain(m.update_all_waiting());
    await act(async () => finish([{ server: first, state: { status: 'atualizado', warnings: [] } }]));
    expect(el.textContent).toContain(m.update_all_updated());
  });

  it.each([
    [{ status: 'consultando' }, () => m.update_all_checking()],
    [{ status: 'iniciando' }, () => m.update_all_starting()],
    [{ status: 'esperando', error: 'fixture-transient-network' }, () => m.update_all_waiting()],
    [{ status: 'em_dia' }, () => m.update_all_up_to_date()],
    [{ status: 'travado', reason: 'branch' }, () => m.update_all_held_branch()],
    [{ status: 'travado', reason: 'mudancas' }, () => m.update_all_held_changes()],
    [{ status: 'travado', reason: 'rodando' }, () => m.update_all_held_running()],
    [{ status: 'travado', reason: 'falta' }, () => m.update_all_held_missing()],
    [{ status: 'atualizado' }, () => m.update_all_updated()],
    [{ status: 'falhou', error: 'fixture-failure' }, () => m.update_all_failed({ erro: 'fixture-failure' })],
    [{ status: 'falhou', errorCode: 'silent' }, () => m.update_all_failed({ erro: m.update_all_silent() })],
    [{ status: 'falhou', errorCode: 'timeout' }, () => m.update_all_failed({ erro: m.update_all_timeout() })],
  ] satisfies [Omit<UpdateAllState, 'warnings'>, () => string][])('mostra o estado do core traduzido: %j', async (value, expected) => {
    mocks.updateAll.mockImplementation(async (_servers, onChange) => {
      const state: UpdateAllState = { ...value, warnings: [] };
      onChange(first.id, state);
      return [{ server: first, state }];
    });
    await render(); await click(m.update_all_button({ n: '2' }));
    expect(el.textContent).toContain(expected());
    expect(el.textContent).not.toContain('fixture-transient-network');
  });

  it('confirma pela folha com os avisos do servidor ativo; cancelar não começa a rodada', async () => {
    mocks.confirm = false;
    await render(); await click(m.update_all_button({ n: '2' }));
    expect(mocks.push).toHaveBeenCalledWith('/update-confirm');
    expect(mocks.updateAll).not.toHaveBeenCalled();
    expect(el.querySelector(`[aria-label="${m.sessao_fechar()}"]`)).toBeNull();
  });

  it('lê os avisos de cada máquina, deixa de fora quem falhou e repassa o aceite de cada uma', async () => {
    const { currentConfirmRequest } = await import('../updates/pending');
    let machines: unknown;
    mocks.push.mockImplementationOnce((href: unknown) => { if (href === '/update-confirm') machines = currentConfirmRequest()?.machines; });
    const prepared = { run: [{ server: first, notes: null }], failed: [second], offline: [] };
    mocks.prepare.mockResolvedValue(prepared);
    mocks.updateAll.mockResolvedValue([]);
    mocks.accept = { a: { ids: ['mig'], mode: 'package' } };
    await render(); await click(m.update_all_button({ n: '2' }));
    expect(mocks.prepare).toHaveBeenCalledWith([first, second], expect.objectContaining({ knownOffline: expect.any(Function) }));
    await expect(machines).resolves.toEqual(prepared);
    expect(mocks.updateAll).toHaveBeenCalledWith([first], expect.any(Function), { accept: { a: { ids: ['mig'], mode: 'package' } }, prepared });
  });

  it('mostra quanto falta, a máquina fora do ar deixada de fora e o fim com resumo e Fechar', async () => {
    const off = { ...first, id: 'off', label: 'fixture-offline' };
    mocks.prepare.mockResolvedValue({ run: [first, second].map((server) => ({ server, notes: null })), failed: [off], offline: [off] });
    let publish!: (id: string, state: UpdateAllState) => void;
    let finish!: (results: UpdateAllResult[]) => void;
    mocks.updateAll.mockImplementation((_servers, onChange) => {
      publish = onChange;
      return new Promise<UpdateAllResult[]>((resolve) => { finish = resolve; });
    });
    await render([first, second, off]);
    await click(m.update_all_button({ n: '3' }));
    expect(el.textContent).toContain(m.update_all_summary_progress({ done: '0', total: '2' }));
    expect(el.textContent).toContain(m.update_all_offline_skipped());
    expect(el.textContent).toContain(m.update_all_close_background());
    await act(async () => publish(second.id, { status: 'em_dia', warnings: [] }));
    expect(el.textContent).toContain(m.update_all_summary_progress({ done: '1', total: '2' }));
    await act(async () => finish([{ server: first, state: { status: 'atualizado', warnings: [] } }, { server: second, state: { status: 'em_dia', warnings: [] } }]));
    expect(el.textContent).toContain(m.update_all_done_title());
    expect(el.textContent).toContain(`${m.update_all_done_ok()} · ${m.update_all_count_updated_one()}, ${m.update_all_count_current_one()}, ${m.update_all_count_offline_one()}`);
    expect(el.textContent).toContain(m.update_all_close());
    expect(el.textContent).not.toContain(m.update_all_close_background());
  });

  it('máquina que cai durante a rodada conta como problema; uma máquina usa o singular no andamento', async () => {
    mocks.prepare.mockResolvedValue({ run: [{ server: first, notes: null }], failed: [], offline: [] });
    let finish!: (results: UpdateAllResult[]) => void;
    mocks.updateAll.mockImplementation(() => new Promise<UpdateAllResult[]>((resolve) => { finish = resolve; }));
    await render();
    await click(m.update_all_button({ n: '2' }));
    expect(el.textContent).toContain(m.update_all_summary_progress_one({ done: '0' }));
    await act(async () => finish([{ server: first, state: { status: 'fora_do_ar', warnings: [] } }]));
    expect(el.textContent).toContain(`${m.update_all_done_issues()} · ${m.update_all_count_issue_one()}`);
    expect(el.textContent).not.toContain(m.update_all_count_offline_one());
  });

  it('quem falhou antes da folha aparece na lista com o motivo e conta como problema no fim', async () => {
    const broken = { ...first, id: 'broken', label: 'fixture-broken' };
    const quiet = { ...first, id: 'quiet', label: 'fixture-quiet' };
    mocks.prepare.mockResolvedValue({ run: [{ server: first, notes: null }], failed: [broken, quiet], offline: [],
      reasons: { broken: '503: fixture-search' } });
    mocks.updateAll.mockResolvedValue([{ server: first, state: { status: 'atualizado', warnings: [] } }]);
    await render([first, broken, quiet]);
    await click(m.update_all_button({ n: '3' }));
    expect(el.textContent).toContain(broken.label);
    expect(el.textContent).toContain(m.update_all_failed({ erro: '503: fixture-search' }));
    expect(el.textContent).toContain(m.update_all_failed({ erro: m.update_notes_failed() }));
    expect(el.textContent).toContain(`${m.update_all_done_issues()} · ${m.update_all_count_updated_one()}, ${m.update_all_count_issue_other({ n: '2' })}`);
    expect(mocks.notification).toHaveBeenCalledWith('error');
  });

  it('rodada que cai marca como falha a linha que ainda esperava, com o motivo', async () => {
    let publish!: (id: string, state: UpdateAllState) => void;
    let fail!: (error: Error) => void;
    mocks.updateAll.mockImplementation((_servers, onChange) => {
      publish = onChange;
      return new Promise<UpdateAllResult[]>((_resolve, reject) => { fail = reject; });
    });
    await render(); await click(m.update_all_button({ n: '2' }));
    await act(async () => publish(first.id, { status: 'em_dia', warnings: [] }));
    await act(async () => fail(new Error('fixture-crash')));
    expect(el.textContent).toContain(m.update_all_up_to_date());
    expect(el.textContent).toContain(m.update_all_failed({ erro: 'fixture-crash' }));
    expect(el.textContent).not.toContain(m.update_all_checking());
  });

  it('servidor ativo atualizado abre "O que chegou para você" ao fechar os resultados', async () => {
    const { peekShownNews, markShownNews, whatsNewHref } = await import('../updates/pending');
    mocks.arrived.mockResolvedValue({ news: [{ id: 'n1', title: 'fixture-news', kind: 'new', text: '', platforms: 'all', try_it: null, animation: null }], through: 3 });
    mocks.updateAll.mockImplementation(async () => [{ server: second, state: { status: 'atualizado', warnings: [] } }]);
    await render(); await click(m.update_all_button({ n: '2' }));
    expect(mocks.arrived).toHaveBeenCalledWith(second);
    expect(mocks.push).not.toHaveBeenCalledWith(whatsNewHref(second.id));
    await click(m.sessao_fechar());
    await act(async () => { await vi.waitFor(() => expect(mocks.push).toHaveBeenLastCalledWith(whatsNewHref(second.id))); });
    expect(peekShownNews(second.id).cards.map((n) => n.id)).toEqual(['n1']);
    // A rota é falsa: a folha abriria e consumiria a lista, que senão fica para o teste seguinte.
    markShownNews(second.id);
  });

  it('servidor ativo sem novidade para o celular não abre nada', async () => {
    const { whatsNewHref } = await import('../updates/pending');
    mocks.arrived.mockResolvedValue({ news: [{ id: 'd1', title: 'fixture-desktop', kind: 'new', text: '', platforms: 'desktop', try_it: null, animation: null }], through: 4 });
    mocks.updateAll.mockImplementation(async () => [{ server: second, state: { status: 'atualizado', warnings: [] } }]);
    await render(); await click(m.update_all_button({ n: '2' }));
    await click(m.sessao_fechar());
    // Lista vazia depois do filtro também marca visto; a marcação é o sinal de que a leitura terminou.
    await act(async () => { await vi.waitFor(() => expect(mocks.seen).toHaveBeenCalledWith(second, expect.any(String), 4)); });
    expect(mocks.push).not.toHaveBeenCalledWith(whatsNewHref(second.id));
  });

  it('vibra sucesso no resultado concluído', async () => {
    mocks.updateAll.mockImplementation(async (_servers, onChange) => {
      const state: UpdateAllState = { status: 'atualizado', warnings: [] };
      onChange(first.id, state);
      return [{ server: first, state }];
    });
    await render(); await click(m.update_all_button({ n: '2' }));
    expect(mocks.notification).toHaveBeenCalledWith('success');
  });

  it('mostra erro geral de uma rodada rejeitada e uma lista vazia sem inventar sucesso', async () => {
    mocks.updateAll.mockRejectedValueOnce(new Error('fixture-rejected')).mockResolvedValueOnce([]);
    await render(); await click(m.update_all_button({ n: '2' }));
    expect(el.textContent).toContain(m.update_all_failed({ erro: 'fixture-rejected' }));
    await click(m.sessao_fechar()); await click(m.update_all_button({ n: '2' }));
    expect(el.textContent).toContain(m.maquinas_vazio());
    expect(el.textContent).not.toContain(m.update_all_updated());
  });

  it('com a tela desmontada, a rodada termina sem desenhar nada e ainda avisa o resultado pela vibração', async () => {
    let publish!: (id: string, state: UpdateAllState) => void;
    let finish!: (results: UpdateAllResult[]) => void;
    mocks.updateAll.mockImplementation((_servers, onChange) => {
      publish = onChange;
      return new Promise<UpdateAllResult[]>((resolve) => { finish = resolve; });
    });
    await render(); await click(m.update_all_button({ n: '2' }));
    await act(async () => root.render(null));
    await act(async () => {
      const state: UpdateAllState = { status: 'atualizado', warnings: [] };
      publish(first.id, state); finish([{ server: first, state }]);
    });
    expect(mocks.notification).toHaveBeenCalledWith('success');
    expect(el.textContent).toBe('');
  });
});
