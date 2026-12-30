// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('react-native-reanimated', async (original) => (await import('./motion.nativeSetup')).withMotion(await original<object>()));
vi.mock('expo-router', () => ({ router: { push: vi.fn() }, useIsFocused: () => true }));
vi.mock('expo-secure-store', () => ({ getItemAsync: vi.fn(async () => null), setItemAsync: vi.fn(async () => {}), deleteItemAsync: vi.fn(async () => {}) }));
vi.mock('expo-constants', () => ({ default: { expoConfig: { version: '2.14.0' } } }));
vi.mock('expo-blur', async () => ({ BlurView: (await import('react-native')).View, BlurTargetView: (await import('react-native')).View }));
vi.mock('expo-glass-effect', async () => ({ GlassView: (await import('react-native')).View, isLiquidGlassAvailable: () => false }));
vi.mock('expo-file-system', () => ({ Directory: class {}, File: class {}, Paths: { cache: '/tmp', document: '/tmp' } }));
vi.mock('react-native-keyboard-controller', async () => ({ KeyboardAvoidingView: (await import('react-native')).View }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ open, children }: { open?: boolean; children: ReactNode }) => (open ? <div role="dialog">{children}</div> : null) }));
vi.mock('sonner-native', () => ({ toast: { error: vi.fn(), success: vi.fn() }, Toaster: () => null }));

import * as m from '@hangar/core/src/paraglide/messages';
import { prefs } from '../../stores/prefs';
import { useServers } from '../../stores/servers';
import { fakeNetwork, fakeServer, type FakeMachine } from './fakeMachines.nativeSetup';
import { MachineSend, SendBar, useMachineSend } from './MachineSend';
import { useSendMoving, useSendSlots } from './sendStore';
import { _resetMainMachineForTests, useMainMachineFollow } from './store';

const SITE = 'git.exemplo.com';
const SKILL = { entry: 'claude_skills/skills/revisar', kind: 'only_main', main_version: 'a' };
const PLUGIN = { entry: 'claude_plugins/notas@loja', kind: 'only_main', main_version: 'b' };
const choice = { main: 'casa', apart: [] as string[], stamp: 10, origin: 'casa' };
const network = (mesa: Partial<FakeMachine>, casa: Partial<FakeMachine> = {}): Record<string, FakeMachine> => ({
  casa: { choice, sends: true, manifest: {}, ...casa }, mesa: { choice, sends: true, manifest: {}, ...mesa },
});

let root: Root;
let container: HTMLDivElement;
const done = vi.fn();
const target = (label: string) => container.querySelector<HTMLElement>(`[role="dialog"] [aria-label="${label}"]`) ?? container.querySelector<HTMLElement>(`[aria-label="${label}"]`);
const click = async (label: string) => {
  const found = target(label);
  expect(found, label).toBeTruthy();
  await act(async () => { found!.click(); await vi.advanceTimersByTimeAsync(0); });
};
const tick = async (ms: number) => { for (let left = ms; left > 0; left -= 250) await act(async () => { await vi.advanceTimersByTimeAsync(Math.min(left, 250)); }); };
const posts = (calls: ReturnType<typeof fakeNetwork>) => calls.filter(({ request }) => request.startsWith('POST')).map(({ machine, request, body }) => ({ machine, path: request.replace('POST /api/main-machine/', ''), body }));

function Page() {
  const server = fakeServer('mesa');
  useMainMachineFollow(true, 1_000, useSendMoving('mesa'));
  const sending = useMachineSend(server);
  return sending ? <><MachineSend server={server} sending={sending} /><SendBar server={server} sending={sending} onDone={done} /></> : null;
}
const render = async () => { await act(async () => { root.render(<Page />); await vi.advanceTimersByTimeAsync(0); }); await tick(1_000); };

beforeEach(() => {
  vi.useFakeTimers();
  done.mockReset();
  prefs.clearAll();
  _resetMainMachineForTests();
  useSendSlots.setState({}, true);
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa')], activeId: 'casa', ready: true, vaultReadable: true, aviso: null });
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

it('sends what is marked, says why the plugin did not go in, sends the Git login on request and finishes', async () => {
  const machines = network({ differences: [SKILL, PLUGIN], logins: [{ site: SITE, ready: false }] }, { logins: [{ site: SITE, ready: true }] });
  const { mesa } = machines;
  const calls = fakeNetwork(machines, (_machine, path) => {
    if (path.endsWith('/git-login')) { mesa.logins = [{ site: SITE, ready: true }]; return; }
    const ready = mesa.logins![0].ready;
    mesa.differences = ready ? [] : [PLUGIN];
    mesa.syncs = ready ? [] : [{ id: '1', entry: PLUGIN.entry, state: 'failed', code: 'config_sync_marketplace_login', detail: SITE }];
  });
  await render();
  expect(container.textContent).toContain(m.main_machine_send_pending_many({ count: 2 }));

  await click(m.main_machine_send_button({ machine: 'mesa' }));
  expect(posts(calls)).toEqual([]);
  await click(m.main_machine_send_confirm());
  await tick(1_000);
  expect(posts(calls).map(({ machine, path }) => [machine, path])).toEqual([['mesa', 'differences/send']]);
  expect(posts(calls)[0].body.entries.map((one: { entry: string }) => one.entry)).toEqual([SKILL.entry, PLUGIN.entry]);
  expect(container.textContent).toContain(m.main_machine_send_plugin_failed());
  expect(container.textContent).toContain(m.main_machine_send_no_login());

  await click(m.main_machine_send_button_login());
  expect(target(m.main_machine_send_login_confirm())).toBeTruthy();
  expect(container.textContent).toContain(m.main_machine_send_login_body({ machine: 'mesa', sites: SITE }));
  await click(m.main_machine_send_login_confirm());
  await tick(1_000);
  expect(posts(calls).slice(1).map(({ machine, path, body }) => [machine, path, body.site ?? body.entries.map((one: { entry: string }) => one.entry)]))
    .toEqual([['mesa', 'git-login', SITE], ['mesa', 'differences/send', [PLUGIN.entry]]]);
  expect(container.textContent).toContain(m.main_machine_send_equal({ main: 'casa' }));
  expect(container.textContent).toContain(m.main_machine_send_login_sent({ machine: 'mesa' }));

  await click(m.main_machine_send_done());
  expect(done).toHaveBeenCalledTimes(1);
});

it('what the person unmarks stays, and the Git login only goes if turned on', async () => {
  const machines = network({ differences: [SKILL, PLUGIN], logins: [{ site: SITE, ready: false }] }, { logins: [{ site: SITE, ready: true }] });
  const calls = fakeNetwork(machines);
  await render();
  expect(container.textContent).toContain(m.main_machine_send_login_off());
  await click(m.shared_config_item_claude_plugins());
  const boxes = [...container.querySelectorAll<HTMLElement>(`[role="checkbox"][aria-label="${m.shared_config_item_claude_plugins()}"]`)];
  await act(async () => { boxes[0].click(); });
  await click(m.main_machine_send_button({ machine: 'mesa' }));
  await click(m.main_machine_send_confirm());
  await tick(500);
  expect(posts(calls).map(({ path, body }) => [path, body.entries.map((one: { entry: string }) => one.entry)])).toEqual([['differences/send', [SKILL.entry]]]);
});

it('a refused Git login says why and nothing is sent again', async () => {
  const failed = { id: '1', entry: PLUGIN.entry, state: 'failed', code: 'config_sync_marketplace_login', detail: SITE };
  const calls = fakeNetwork(network({ differences: [PLUGIN], syncs: [failed] }), (_machine, path) => (path.endsWith('/git-login') ? 'main_machine_git_login_missing' : undefined));
  await render();
  await click(m.main_machine_send_button_login());
  await click(m.main_machine_send_login_confirm());
  await tick(500);
  expect(posts(calls).map(({ path }) => path)).toEqual(['git-login']);
  expect(container.textContent).toContain(m.main_machine_err_git_missing());
  expect(target(m.main_machine_send_button_login())).toBeTruthy();
});

it('what the person unmarks after a failure does not go with the Git login', async () => {
  const other = { ...PLUGIN, entry: 'claude_plugins/tarefas@loja' };
  const failed = (entry: string) => ({ id: entry, entry, state: 'failed', code: 'config_sync_marketplace_login', detail: SITE });
  const machines = network({ differences: [PLUGIN, other], syncs: [failed(PLUGIN.entry), failed(other.entry)] });
  const calls = fakeNetwork(machines);
  await render();
  await click(m.shared_config_item_claude_plugins());
  const boxes = [...container.querySelectorAll<HTMLElement>('[role="checkbox"]')];
  expect(boxes).toHaveLength(2);
  await act(async () => { boxes[1].click(); });
  await click(m.main_machine_send_button_login());
  await click(m.main_machine_send_login_confirm());
  await tick(1_000);
  expect(posts(calls).filter(({ path }) => path === 'differences/send').map(({ body }) => body.entries.map((one: { entry: string }) => one.entry))).toEqual([[PLUGIN.entry]]);
});

it('without the main machine in the app, the differences still go', async () => {
  useServers.setState({ servers: [fakeServer('mesa'), fakeServer('sala')], activeId: 'mesa' });
  const calls = fakeNetwork(network({ differences: [SKILL] }));
  await render();
  expect(container.textContent).toContain(m.main_machine_send_extras_no_main());
  await click(m.main_machine_send_button({ machine: 'mesa' }));
  await click(m.main_machine_send_confirm());
  await tick(500);
  expect(posts(calls).map(({ path }) => path)).toEqual(['differences/send']);
});

it('what was left as it was can be reviewed', async () => {
  const machines = network({ kept: [SKILL.entry] });
  const calls = fakeNetwork(machines, () => { Object.assign(machines.mesa, { kept: [], differences: [SKILL] }); });
  await render();
  expect(target(m.main_machine_send_button({ machine: 'mesa' }))).toBeNull();
  await click(m.main_machine_send_kept_row_one());
  await tick(500);
  expect(posts(calls)).toEqual([{ machine: 'mesa', path: 'differences/ask', body: { entries: [SKILL.entry] } }]);
  expect(target(m.main_machine_send_button({ machine: 'mesa' }))).toBeTruthy();
  expect(target(m.main_machine_send_decide_other())).toBeTruthy();
});

it('a connection that drops and returns keeps what the person unmarked', async () => {
  const machines = network({ differences: [SKILL] });
  const calls = fakeNetwork(machines);
  await render();
  const box = container.querySelector<HTMLElement>(`[role="checkbox"][aria-label="${m.shared_config_item_claude_skills()}"]`);
  await act(async () => { box!.click(); });
  machines.mesa.error = 'main_machine_main_offline';
  await tick(2_000);
  expect(container.querySelector('[role="checkbox"]')).toBeNull();
  machines.mesa.error = null;
  await tick(2_000);
  await click(m.main_machine_send_button({ machine: 'mesa' }));
  await tick(500);
  expect(container.querySelector('[role="dialog"]')).toBeNull();
  expect(posts(calls)).toEqual([]);
});

it('a machine with an old Hangar says so instead of offering to send', async () => {
  fakeNetwork(network({ differences: [SKILL], sends: false }));
  await render();
  expect(container.textContent).toContain(m.main_machine_send_old({ machine: 'mesa' }));
  expect(target(m.main_machine_send_button({ machine: 'mesa' }))).toBeNull();
});
