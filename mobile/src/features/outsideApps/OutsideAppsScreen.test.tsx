// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { outsideApp, outsideAppCopy, type OutsideDeed, type OutsideSession } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ push: vi.fn(), copied: [] as string[], copies: true }));
vi.mock('expo-router', () => ({ useIsFocused: () => true, useRouter: () => ({ push: h.push }), router: { push: h.push } }));
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 0 }));
vi.mock('expo-clipboard', () => ({ setStringAsync: async (text: string) => { if (h.copies) h.copied.push(text); return h.copies; } }));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
vi.mock('react-native-keyboard-controller', async () => { const { ScrollView, View } = await import('react-native'); return { KeyboardAvoidingView: View, KeyboardAwareScrollView: ScrollView }; });
vi.mock('sonner-native', () => ({ toast: { error: vi.fn(), success: vi.fn() }, Toaster: () => null }));
// Cascas nativas: a folha, a página com o cabeçalho e as imagens que só o Metro lê.
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ open, children }: { open?: boolean; children: ReactNode }) => (open ? createElement('section', null, children) : null) }));
vi.mock('../config/Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('./AppLogo', () => ({ AppLogo: () => null }));

import { prefs } from '../../stores/prefs';
import { useServers } from '../../stores/servers';
import { mountElement, setFieldValue, unmountAll } from '../../tests/dom';
import { RootLayerHost } from '../../ui/RootLayer';
import { useMainMachine, _resetMainMachineForTests } from '../mainMachine/store';
import { ADDRESS, fakeHangar, MESA, MUSE, SERVER } from './fakeHangar.nativeSetup';
import OutsideAppsScreen from './OutsideAppsScreen';

const app = { app: 'Muse' };
const REQUEST = { id: 'r1', code: '4821', name: 'Muse', returns_to: 'meta.ai' };
type Hangar = ReturnType<typeof fakeHangar>;
/** A entrada aberta pela tela, noutro ponto da ligação. */
const at = (hangar: Hangar, stage: 'found' | 'linking' | 'linked', app_id?: string) => ({ ...hangar.view.window!, stage, app_id });
const closes = (hangar: Hangar) => hangar.requests().filter((request) => request.startsWith('DELETE /window/'));
let container: HTMLElement;
const text = () => container.textContent ?? '';
/** As leituras correm em sequência: cada volta deixa a resposta de uma chegar. */
async function tick() {
  for (let i = 0; i < 5; i++) await act(async () => { await vi.advanceTimersByTimeAsync(0); });
}
/** O último com o rótulo: a folha e a tela cheia ficam por cima da página. */
const button = (label: string) => [...container.querySelectorAll('button')].filter((one) => one.getAttribute('aria-label') === label || one.textContent === label).at(-1);
async function press(label: string) {
  const target = button(label);
  expect(target, label).toBeDefined();
  await act(async () => { target!.click(); await vi.advanceTimersByTimeAsync(0); });
  await tick();
}
async function open(servers = [SERVER]) {
  useServers.setState({ servers, activeId: servers[0].id, ready: true, vaultReadable: true, aviso: null });
  container = await mountElement(<><OutsideAppsScreen /><RootLayerHost /></>);
  await tick();
}

beforeEach(() => { vi.useFakeTimers(); prefs.clearAll(); _resetMainMachineForTests(); h.push.mockClear(); h.copied = []; h.copies = true; });
afterEach(async () => { await unmountAll(); vi.unstubAllGlobals(); vi.useRealTimers(); });

it('conecta o Muse do começo ao fim, e o cartão dele aparece ao continuar', async () => {
  const hangar = fakeHangar();
  await open();
  expect(text()).not.toContain(m.outside_apps_host({ machine: 'casa' }));
  await press(m.outside_apps_connect_app(app));
  expect(hangar.calls.find((call) => call.request === 'POST /window')?.body).toEqual({ app: 'muse', id: hangar.view.window?.id });
  expect(text()).toContain(m.outside_apps_steps_title(app));
  await press(m.outside_apps_copy_message());
  expect(h.copied).toEqual([outsideAppCopy(outsideApp('muse'), ADDRESS)]);
  expect(text()).toContain(m.outside_apps_step_waiting(app));
  hangar.change({ window: at(hangar, 'found'), requests: [REQUEST] });
  await tick();
  expect(text()).toContain(m.outside_apps_allow_body({ code: '4821' }));
  await press(m.outside_apps_allow());
  expect(hangar.calls.find((call) => call.request === 'POST /requests/r1')?.body).toEqual({ decision: 'allow' });
  hangar.change({ window: at(hangar, 'linking'), requests: [] });
  await tick();
  expect(text()).toContain(m.outside_apps_linking_title(app));
  hangar.change({ window: at(hangar, 'linked', MUSE.id), apps: [MUSE] });
  await tick();
  expect(text()).toContain(m.outside_apps_done_title(app));
  await press(m.outside_apps_continue());
  expect(text()).not.toContain(m.outside_apps_done_title(app));
  expect(text()).toContain(m.outside_apps_idea_title(app));
  expect(closes(hangar)).toHaveLength(1);
  expect(hangar.view.window).toBeNull();
});

it('sair antes do fim fecha a entrada, e o app não fica esperando sem a tela à vista', async () => {
  const hangar = fakeHangar();
  await open();
  await press(m.outside_apps_connect_app(app));
  const id = hangar.view.window?.id;
  await press(m.comum_voltar());
  expect(closes(hangar)).toEqual([`DELETE /window/${id}`]);
  await press(m.sessao_fechar());
  expect(button(m.sessao_fechar())).toBeUndefined();
  expect(closes(hangar)).toHaveLength(1);
});

it('o pedido de abrir cuja resposta se perdeu ainda fecha a entrada, e tentar de novo abre outra', async () => {
  const hangar = fakeHangar();
  hangar.lostOpens = 1;
  await open();
  await press(m.outside_apps_connect_app(app));
  expect(text()).toContain(m.outside_apps_action_failed());
  const first = hangar.calls.find((call) => call.request === 'POST /window')?.body as { id: string };
  expect(closes(hangar)).toEqual([`DELETE /window/${first.id}`]);
  expect(hangar.view.window).toBeNull();
  await press(m.outside_apps_connect_app(app));
  expect(text()).toContain(m.outside_apps_steps_title(app));
  expect(hangar.view.window?.id).not.toBe(first.id);
  expect(closes(hangar)).toHaveLength(1);
});

it('fechar que não chegou se repete sem segurar a tela', async () => {
  const hangar = fakeHangar();
  await open();
  await press(m.outside_apps_connect_app(app));
  hangar.lostCloses = 2;
  await press(m.comum_voltar());
  expect(text()).toContain(m.outside_apps_intro_title());
  expect(hangar.view.window).not.toBeNull();
  await act(async () => { await vi.advanceTimersByTimeAsync(1_000); });
  await act(async () => { await vi.advanceTimersByTimeAsync(3_000); });
  await tick();
  expect(closes(hangar)).toHaveLength(3);
  expect(hangar.view.window).toBeNull();
});

it('a entrada que outro aparelho abriu encerra a desta tela, e sair daqui não a fecha', async () => {
  const hangar = fakeHangar();
  await open();
  await press(m.outside_apps_connect_app(app));
  const other = { ...at(hangar, 'found'), id: 'outro-aparelho' };
  hangar.change({ window: other, requests: [REQUEST] });
  await tick();
  expect(text()).toContain(m.outside_apps_expired_title());
  expect(button(m.outside_apps_allow())).toBeUndefined();
  await press(m.comum_voltar());
  await press(m.sessao_fechar());
  expect(closes(hangar)).not.toContain('DELETE /window/outro-aparelho');
  expect(hangar.view.window).toEqual(other);
});

it('com vários pedidos, autoriza só o do código escolhido', async () => {
  const hangar = fakeHangar();
  await open();
  await press(m.outside_apps_connect_app(app));
  hangar.change({ window: at(hangar, 'found'), requests: [REQUEST, { ...REQUEST, id: 'r2', code: '1357' }] });
  await tick();
  expect(text()).toContain(m.outside_apps_allow_many(app));
  expect(text()).toContain(m.outside_apps_code({ code: '4821' }));
  await press(m.outside_apps_allow());
  expect(hangar.requests().filter((request) => request.startsWith('POST /requests/'))).toEqual(['POST /requests/r2']);
});

it('cópia recusada pelo aparelho aparece, e o passo não anda', async () => {
  fakeHangar();
  h.copies = false;
  await open();
  await press(m.outside_apps_connect_app(app));
  await press(m.outside_apps_copy_message());
  expect(text()).toContain(m.outside_apps_copy_failed());
  expect(text()).not.toContain(m.outside_apps_step_waiting(app));
});

it('sem o Hangar Connect, leva a ligá-lo', async () => {
  fakeHangar({ address: null });
  await open();
  await press(m.outside_apps_need_connect_open());
  expect(h.push).toHaveBeenCalledWith('/connect');
});

it('recado que não foi guardado continua no campo; guardado, sai', async () => {
  const hangar = fakeHangar({ apps: [MUSE] });
  await open();
  const field = () => container.querySelector('textarea')!;
  await act(async () => setFieldValue(field(), 'veja o PR'));
  hangar.writeStatus = 500;
  await press(m.outside_apps_notes_leave());
  expect(text()).toContain(m.outside_apps_notes_failed());
  expect(field().value).toBe('veja o PR');
  hangar.writeStatus = 200;
  await press(m.outside_apps_notes_leave());
  expect(hangar.calls.at(-1)).toEqual({ request: 'POST /muse-1/notes', body: { text: 'veja o PR' } });
  expect(field().value).toBe('');
});

it('desconectar só depois de confirmar', async () => {
  const hangar = fakeHangar({ apps: [MUSE] });
  await open();
  await press(m.outside_apps_disconnect());
  expect(text()).toContain(m.outside_apps_disconnect_title(app));
  expect(hangar.requests()).not.toContain('DELETE /muse-1');
  await press(m.outside_apps_disconnect());
  expect(hangar.requests()).toContain('DELETE /muse-1');
});

/** Passa o tempo de reler qual é a principal. */
const reread = async () => { await act(async () => { await vi.advanceTimersByTimeAsync(10_000); }); await tick(); };

it('com outra máquina ativa, tudo vai para a principal, e a tela diz qual é', async () => {
  const hangar = fakeHangar();
  hangar.machines = { mesa: { main: 'casa', apps: null }, casa: { main: 'casa' } };
  await open([MESA, SERVER]);
  expect(text()).toContain(m.outside_apps_host({ machine: 'casa' }));
  // A outra, sem a rota dos apps, não vira aviso.
  expect(text()).not.toContain(m.outside_apps_load_failed());
  await press(m.outside_apps_connect_app(app));
  expect(hangar.requests()).toContain('POST /window');
  expect(hangar.requests().filter((request) => request.startsWith('mesa '))).toEqual(['mesa GET /']);
});

it('sem principal escolhida, abre a escolha e segue sozinha depois dela', async () => {
  const hangar = fakeHangar();
  hangar.machines = { casa: { main: null }, mesa: { main: null, apps: [] } };
  await open([SERVER, MESA]);
  expect(text()).toContain(m.outside_apps_host_choose_title());
  expect(hangar.calls).toEqual([]);
  await press(m.outside_apps_host_choose());
  expect(useMainMachine.getState().asking).toBe(true);
  hangar.machines = { casa: { main: 'casa' }, mesa: { main: 'casa', apps: [] } };
  await reread();
  expect(text()).not.toContain(m.outside_apps_host_choose_title());
  expect(button(m.outside_apps_connect_app(app))).toBeDefined();
});

it('com a principal desligada, diz isso e não oferece conectar', async () => {
  const hangar = fakeHangar();
  hangar.machines = { casa: { main: 'casa', off: true }, mesa: { main: 'casa', apps: [] } };
  // O nome dela já é conhecido de quando respondia.
  await open([{ ...SERVER, lan: { url: '', id: 'casa' } }, MESA]);
  expect(text()).toContain(m.outside_apps_host_off({ machine: 'casa' }));
  expect(button(m.outside_apps_connect_app(app))).toBeUndefined();
});

it('uma falha só da principal não tira a lista da tela; a segunda seguida, sim', async () => {
  const hangar = fakeHangar();
  const casa = { main: 'casa', off: false };
  hangar.machines = { casa, mesa: { main: 'casa', apps: [] } };
  await open([{ ...SERVER, lan: { url: '', id: 'casa' } }, MESA]);
  casa.off = true;
  await reread();
  expect(button(m.outside_apps_connect_app(app))).toBeDefined();
  expect(text()).not.toContain(m.outside_apps_host_off({ machine: 'casa' }));
  await reread();
  expect(text()).toContain(m.outside_apps_host_off({ machine: 'casa' }));
  casa.off = false;
  await reread();
  expect(button(m.outside_apps_connect_app(app))).toBeDefined();
});

it('com a principal fora deste app, diz onde adicioná-la', async () => {
  const hangar = fakeHangar();
  hangar.machines = { casa: { main: 'sala' }, mesa: { main: 'sala', apps: [] } };
  await open([SERVER, MESA]);
  expect(text()).toContain(m.outside_apps_host_missing());
});

it('o app que ficou em outra máquina aparece, e desconectar vai para ela', async () => {
  const hangar = fakeHangar();
  hangar.machines = { casa: { main: 'casa' }, mesa: { main: 'casa', apps: [MUSE] } };
  await open([SERVER, MESA]);
  const stray = m.outside_apps_stray({ app: 'Muse', machine: 'mesa' });
  expect(text()).toContain(stray);
  await press(`${m.outside_apps_disconnect()}: ${stray}`);
  expect(text()).toContain(m.outside_apps_disconnect_title(app));
  expect(hangar.requests()).not.toContain('mesa DELETE /muse-1');
  await press(m.outside_apps_disconnect());
  expect(hangar.requests()).toContain('mesa DELETE /muse-1');
  expect(hangar.requests()).not.toContain('DELETE /muse-1');
  expect(text()).not.toContain(stray);
  await reread();
  expect(hangar.requests().filter((request) => request === 'mesa GET /')).toHaveLength(1);
});

it('o app preso numa máquina que voltou a responder é lido na volta', async () => {
  const hangar = fakeHangar();
  const mesa = { main: 'casa', apps: [MUSE], off: true };
  hangar.machines = { casa: { main: 'casa' }, mesa };
  await open([SERVER, { ...MESA, lan: { url: '', id: 'mesa' } }]);
  const stray = m.outside_apps_stray({ app: 'Muse', machine: 'mesa' });
  expect(text()).not.toContain(stray);
  mesa.off = false;
  await reread();
  expect(text()).toContain(stray);
});

it('sessão fechada ou de que não se sabe não oferece abrir, e só a fechada se diz fechada', async () => {
  const session = (state: OutsideSession['state']): OutsideSession => ({ session: 'api', at: 1, state, delivered: false });
  const hangar = fakeHangar({ apps: [{ ...MUSE, opened: [session('working')] }] });
  await open();
  expect(button(m.outside_apps_open_session())).toBeDefined();
  hangar.change({ apps: [{ ...MUSE, opened: [session('unknown')] }] });
  await tick();
  expect(text()).toContain(m.outside_apps_session_unknown(app));
  expect(button(m.outside_apps_open_session())).toBeUndefined();
  hangar.change({ apps: [{ ...MUSE, opened: [session('closed')] }] });
  await tick();
  expect(text()).toContain(m.outside_apps_session_closed(app));
  expect(button(m.outside_apps_open_session())).toBeUndefined();
});

/** `count` ações, uma por minuto até agora, da mais nova à mais velha; o alvo diz qual é cada uma. */
const deeds = (count: number, newest = count): OutsideDeed[] => Array.from({ length: count }, (_, index) =>
  ({ id: newest - index, at: Math.floor(Date.now() / 1000) - index * 60, action: 'sent', target: `alvo-${newest - index}.`, ok: true }));
/** O app fez mais alguma coisa: a lista nova e o aviso dela na vista. */
const did = (hangar: Hangar, list: OutsideDeed[] | null, last_deed: number) => { hangar.deeds = list; hangar.change({ apps: [{ ...MUSE, last_deed }] }); };
const targets = () => text().match(/alvo-\d+\./g) ?? [];

it('mostra as cinco mais novas, abre tudo, busca as mais antigas e recolhe', async () => {
  const hangar = fakeHangar({ apps: [MUSE] });
  hangar.deeds = deeds(40);
  await open();
  expect(text()).toContain(m.outside_apps_history_title(app));
  expect(targets()).toEqual(['alvo-40.', 'alvo-39.', 'alvo-38.', 'alvo-37.', 'alvo-36.']);
  expect(button(m.outside_apps_history_more())).toBeUndefined();
  await press(m.outside_apps_history_all());
  expect(targets()).toHaveLength(30);
  await press(m.outside_apps_history_more());
  expect(hangar.requests()).toContain('GET /muse-1/history?before=11');
  expect(targets()).toHaveLength(40);
  expect(button(m.outside_apps_history_more())).toBeUndefined();
  await press(m.outside_apps_history_less());
  expect(targets()).toHaveLength(5);
});

it('o que o app acabou de fazer entra no alto sem perder as páginas abertas', async () => {
  const hangar = fakeHangar({ apps: [MUSE] });
  hangar.deeds = deeds(40);
  await open();
  await press(m.outside_apps_history_all());
  await press(m.outside_apps_history_more());
  did(hangar, deeds(41), 41);
  await tick();
  await tick();
  expect(targets()).toHaveLength(41);
  expect(targets()[0]).toBe('alvo-41.');
  // Mais de uma página nova de uma vez: nada fica faltando no meio.
  const all = deeds(90);
  did(hangar, all, 90);
  await tick();
  await tick();
  expect(targets()).toEqual(all.map((deed) => deed.target));
  // Mudança que não é dele não relê a lista.
  const before = hangar.calls.filter((call) => call.request.includes('/history')).length;
  hangar.change({});
  await tick();
  expect(hangar.calls.filter((call) => call.request.includes('/history'))).toHaveLength(before);
});

it('falha na lista do que ele fez aparece, e tentar de novo a traz', async () => {
  const hangar = fakeHangar({ apps: [MUSE] });
  hangar.deeds = deeds(40);
  hangar.historyStatus = 500;
  await open();
  expect(text()).toContain(m.outside_apps_history_failed(app));
  hangar.historyStatus = 200;
  await press(m.outside_apps_retry());
  expect(text()).not.toContain(m.outside_apps_history_failed(app));
  await press(m.outside_apps_history_all());
  hangar.historyStatus = 500;
  await press(m.outside_apps_history_more());
  // A página antiga que falhou não leva as que já estavam abertas.
  expect(text()).toContain(m.outside_apps_history_failed(app));
  expect(targets()).toHaveLength(30);
  hangar.historyStatus = 200;
  await press(m.outside_apps_retry());
  expect(targets()).toHaveLength(40);
});

it('sem nada feito, diz isso; num Hangar sem essa lista, o cartão some', async () => {
  const hangar = fakeHangar({ apps: [MUSE] });
  await open();
  expect(text()).toContain(m.outside_apps_history_empty());
  expect(button(m.outside_apps_history_all())).toBeUndefined();
  did(hangar, null, 1);
  await tick();
  await tick();
  expect(text()).not.toContain(m.outside_apps_history_title(app));
  expect(text()).toContain(m.outside_apps_idea_title(app));
});
