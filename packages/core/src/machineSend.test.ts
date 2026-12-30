import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import { _limparEsfriamentoParaTestes } from './esfriamento';
import {
  askKept, bringGitLogin, machineDecides, machineSendCount, machineSendView, readGitLogins, readSendExtras, sendChosen, sendConfirmText, sendExtras, sendHeadline, sendPhase, sendToMachine,
  type SendEntry, type SendMemory, type SendPicks,
} from './machineSend';
import fixtures from './machineSend.fixtures.json';
import { parseMainMachine, type MainMachineRead, type MainMachineReads } from './mainMachine';
import * as messages from './paraglide/messages';
import { overwriteGetLocale } from './paraglide/runtime';
import { _resetRotasForTests } from './rota';
import type { Server } from './servers';

type Text = string | [string, Record<string, Text>?];
interface Case {
  name: string; machines: { server: string; id: string; read?: unknown }[]; server: string; memory: SendMemory; picks?: SendPicks; login?: boolean;
  state: string | null; reason?: Text; phase?: string; rows?: [string, string, Text[]][]; decide?: number; kept?: number; sites?: string[];
  count?: number; decides?: boolean; chosen?: string[]; headline?: [Text, Text];
}
const cases = fixtures.cases as unknown as Case[];
/** A frase esperada: o caso guarda a chave, para o teste não depender da redação. */
const said = (text: Text): string => {
  if (!Array.isArray(text)) return text;
  const params = Object.fromEntries(Object.entries(text[1] ?? {}).map(([key, value]) => [key, said(value)]));
  return (messages as unknown as Record<string, (params?: Record<string, string>) => string>)[text[0]](params);
};

const serverOf = (id: string): Server => ({ id, label: id, baseUrl: `https://${id}.test`, token: `token-${id}`, lan: { url: '', id } });
const readOf = (read: unknown): MainMachineRead => (typeof read === 'string' ? { state: read as 'offline' } : { state: 'ok', view: parseMainMachine(read)! });
const setup = (machines: Case['machines']): [Server[], MainMachineReads] => [
  machines.map(({ server }) => serverOf(server)),
  Object.fromEntries(machines.filter(({ read }) => read !== undefined).map(({ server, read }) => [server, readOf(read)])),
];
const caseOf = (name: string) => cases.find((one) => one.name === name)!;

beforeEach(() => { overwriteGetLocale(() => 'pt'); });

describe('shared cases', () => {
  it.each(cases)('$name', (one) => {
    const [servers, reads] = setup(one.machines);
    const view = machineSendView(servers, reads, null, one.server, one.memory);
    expect(view?.state ?? null).toBe(one.state);
    expect(machineSendCount(reads, one.server)).toBe(one.count ?? 0);
    expect(machineDecides(reads, one.server)).toBe(one.decides ?? false);
    if (!view) return;
    if (one.reason) expect(view.reason).toBe(said(one.reason));
    if (view.state === 'blocked') expect(view.reason).not.toBe('');
    expect(view.rows.map(({ item, state, text }) => [item, state, text])).toEqual((one.rows ?? []).map(([item, state, text]) => [item, state, text.map(said).join(', ')]));
    expect([view.decide, view.kept, view.sites]).toEqual([one.decide ?? 0, one.kept ?? 0, one.sites ?? []]);
    expect(sendChosen(view, one.picks ?? {}).map(({ entry }) => entry)).toEqual(one.chosen ?? []);
    if (!one.phase) return;
    const phase = sendPhase(view, one.login ?? false);
    expect(phase).toBe(one.phase);
    const [title, body] = one.headline ?? [];
    if (title !== undefined) expect(sendHeadline(view, phase)).toEqual({ title: said(title), body: said(body ?? '') });
  });
});

describe('what the confirmation says', () => {
  it('splits what goes in from what changes and names the site of the login', () => {
    const one = caseOf('what is missing, by type');
    const [servers, reads] = setup(one.machines);
    const view = machineSendView(servers, reads, null, 'mesa', one.memory)!;
    const text = sendConfirmText(view, sendChosen(view, {}), ['git.exemplo.com']);
    expect(text).toContain(messages.main_machine_send_login_body({ machine: 'mesa', sites: 'git.exemplo.com' }));
    expect(text.split('. ').length).toBeGreaterThanOrEqual(3);
  });
});

describe('requests', () => {
  const casa = serverOf('casa');
  const mesa = serverOf('mesa');
  let calls: { machine: string; path: string; method: string; body: unknown }[];
  let reply: (machine: string, path: string) => { status?: number; body: unknown };

  beforeEach(() => {
    calls = [];
    reply = () => ({ body: {} });
    vi.stubGlobal('fetch', vi.fn<typeof fetch>(async (input, init) => {
      const url = new URL(String(input));
      const machine = url.hostname.split('.')[0];
      calls.push({ machine, path: url.pathname + url.search, method: init?.method ?? 'GET', body: typeof init?.body === 'string' ? JSON.parse(init.body) : null });
      const { status = 200, body } = reply(machine, url.pathname + url.search);
      return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
    }));
    configureApi({ getBaseUrl: () => 'https://active.test', getToken: () => 'active-token', origin: null, onUnauthorized: () => {}, createEventSource: vi.fn() });
  });
  afterEach(() => { vi.unstubAllGlobals(); _resetApiEnvForTests(); _resetRotasForTests(); _limparEsfriamentoParaTestes(); });
  const asked = (part: string) => calls.filter(({ path }) => path.includes(part));

  it('sends what is of the main machine with the versions the person saw', async () => {
    const one = caseOf('what is missing, by type');
    const [servers, reads] = setup(one.machines);
    const view = machineSendView(servers, reads, null, 'mesa', one.memory)!;
    expect(await sendToMachine(mesa, reads, sendChosen(view, {}))).toBe('');
    const [sent] = asked('/differences/send');
    expect(sent.machine).toBe('mesa');
    expect((sent.body as { entries: unknown[] }).entries).toEqual([
      { entry: 'claude_skills/revisar', keep: 'main', missing: true, main_version: 'a1' },
      { entry: 'claude_skills/publicar', keep: 'main', version: 'b1', main_version: 'b2' },
      { entry: 'claude_plugins/notas@loja', keep: 'main', missing: true, main_version: 'c1' },
    ]);
  });

  it('says in words why the machine refused', async () => {
    const one = caseOf('what is missing, by type');
    const [servers, reads] = setup(one.machines);
    reply = () => ({ status: 409, body: { detail: 'x', code: 'main_machine_older_version' } });
    const view = machineSendView(servers, reads, null, 'mesa', one.memory)!;
    expect(await sendToMachine(mesa, reads, sendChosen(view, {}))).toBe(messages.main_machine_err_older());
  });

  it('accounts and appearance go in the package, and each one that did not go says so', async () => {
    const entries: SendEntry[] = [
      { entry: 'claude_accounts/trabalho', name: 'trabalho', about: '', kind: 'new', state: 'idle', reason: '', detail: '' },
      { entry: 'claude_skills/revisar', name: 'revisar', about: '', kind: 'new', state: 'idle', reason: '', detail: '' },
    ];
    reply = (machine, path) => (machine === 'mesa' && path.includes('/apply')
      ? { body: { items: { claude_accounts: { status: 'failed', added: [], changed: [], skipped: [], warnings: [] } } } } : { body: {} });
    const failed = await sendExtras(casa, mesa, entries);
    expect(Object.keys(failed)).toEqual(['claude_accounts/trabalho']);
    expect(asked('/bundle').map(({ machine }) => machine)).toEqual(['casa']);
    expect(asked('/apply').map(({ machine }) => machine)).toEqual(['mesa']);
  });

  it('an account that stayed out is named even when the rest of the item went in', async () => {
    const account = (name: string): SendEntry => ({ entry: `claude_accounts/${name}`, name, about: '', kind: 'new', state: 'idle', reason: '', detail: '' });
    reply = (machine, path) => (machine === 'mesa' && path.includes('/apply')
      ? { body: { items: { claude_accounts: { status: 'applied', changed: ['casa'], warnings: [
        { code: 'config_sync_account_failed', params: { account: 'trabalho', error: 'cheio' } }, { code: 'config_sync_account_needs_login', params: { account: 'casa' } },
      ] } } } } : { body: {} });
    expect(await sendExtras(casa, mesa, [account('trabalho'), account('casa')])).toEqual({ 'claude_accounts/trabalho': messages.config_sync_account_failed({ account: 'trabalho', error: 'cheio' }) });
  });

  it('asks again for what the person had left as it was', async () => {
    const one = caseOf('nothing to send, but something was kept');
    const [, reads] = setup(one.machines);
    expect(await askKept(mesa, reads)).toBe('');
    expect(asked('/differences/ask')).toEqual([{ machine: 'mesa', path: '/api/main-machine/differences/ask', method: 'POST', body: { entries: ['claude_skills/minha'] } }]);
  });

  it('appearance only shows where there is an app to receive it', async () => {
    reply = (machine) => ({ body: { items: { hangar_appearance: { hashes: machine === 'casa' ? { theme: 'a' } : {} }, claude_accounts: { hashes: machine === 'casa' ? { trabalho: 'a', casa: 'b' } : { casa: 'b' } } } } });
    expect(await readSendExtras(casa, mesa)).toEqual([{ entry: 'claude_accounts/trabalho', kind: 'new' }]);
  });

  it('offers only the sites the main machine is signed in to and the other is not', async () => {
    reply = (machine) => ({ body: { sites: machine === 'casa'
      ? [{ site: 'git.exemplo.com', ready: true }, { site: 'outro.exemplo.com', ready: false }, { site: 'terceiro.exemplo.com', ready: true }]
      : [{ site: 'git.exemplo.com', ready: false }, { site: 'terceiro.exemplo.com', ready: true }] } });
    expect(await readGitLogins(casa, mesa)).toEqual(['git.exemplo.com']);
  });

  it('asks the machine that needs the login, never carrying it', async () => {
    expect(await bringGitLogin(mesa, 'git.exemplo.com')).toBe('');
    expect(asked('/git-login')).toEqual([{ machine: 'mesa', path: '/api/main-machine/git-login', method: 'POST', body: { site: 'git.exemplo.com' } }]);
    reply = () => ({ status: 409, body: { detail: 'x', code: 'main_machine_git_login_missing' } });
    expect(await bringGitLogin(mesa, 'git.exemplo.com')).toBe(messages.main_machine_err_git_missing());
  });
});
