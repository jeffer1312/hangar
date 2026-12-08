// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { OrgMember, OrgMembersResponse, Server } from '@hangar/core';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const server: Server = { id: 's1', label: 'Casa', baseUrl: 'http://casa.test', token: 't' };
const net = vi.hoisted(() => ({ fetchMembers: vi.fn() }));
// A rede da lista de membros é a única troca: cache, prazo e aviso de lista nova são os do core.
vi.mock('@hangar/core', async (original) => {
  const core = await original<typeof import('@hangar/core')>();
  return { ...core, orgMembersCached: (s: Server, slug: string) => core.orgMembersCached(s, slug, net.fetchMembers) };
});
vi.mock('../../stores/servers', () => ({ useServers: (pick: (s: { servers: Server[] }) => unknown) => pick({ servers: [server] }) }));
vi.mock('../company/OrgPhoto', () => ({
  OrgPhoto: (p: { avatarVersion?: number }) => createElement('span', { 'data-version': String(p.avatarVersion) }),
}));

import { forgetOrgCaches, ORG_MEMBERS_RETRY_MS, rememberOrgMembers } from '@hangar/core';
import { PairPersonPhoto } from './PairPersonPhoto';

const ana = (avatar_version: number): OrgMember => ({ account: 'ana', display_name: null, role: 'member', online: true, avatar_version });
const reply = (members: OrgMember[]): OrgMembersResponse => ({ org: { slug: 'acme', name: 'Acme', role: 'member' }, members });
const person = { account: 'ana', display_name: 'Ana', org_slug: 'acme' };

let container: HTMLElement;
let root: ReturnType<typeof createRoot>;
const version = () => container.querySelector('span')?.getAttribute('data-version');
const mount = () => act(async () => { root.render(createElement(PairPersonPhoto, { serverId: 's1', person, size: 14 })); });
const advance = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

beforeEach(() => {
  vi.useFakeTimers();
  forgetOrgCaches();
  net.fetchMembers.mockReset();
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(() => {
  act(() => root.unmount());
  vi.useRealTimers();
});

it('lista que falhou é lida de novo depois do prazo de 60 s, e para quando chega', async () => {
  net.fetchMembers.mockRejectedValueOnce(new Error('rede')).mockResolvedValue(reply([ana(3)]));
  await mount();
  await advance(0);
  expect(version()).toBe('undefined');
  await advance(ORG_MEMBERS_RETRY_MS - 1);
  expect(net.fetchMembers).toHaveBeenCalledTimes(1);
  await advance(1);
  expect(net.fetchMembers).toHaveBeenCalledTimes(2);
  expect(version()).toBe('3');
  await advance(ORG_MEMBERS_RETRY_MS * 3);
  expect(net.fetchMembers).toHaveBeenCalledTimes(2);
});

it('a foto desmontada não deixa leitura agendada', async () => {
  net.fetchMembers.mockRejectedValue(new Error('rede'));
  await mount();
  act(() => root.render(createElement('div')));
  await advance(ORG_MEMBERS_RETRY_MS * 2);
  expect(net.fetchMembers).toHaveBeenCalledTimes(1);
});

it('a lista nova da tela Empresa troca a foto já montada sem outra busca', async () => {
  net.fetchMembers.mockResolvedValue(reply([ana(1)]));
  await mount();
  await advance(0);
  expect(version()).toBe('1');
  await act(async () => { rememberOrgMembers(server, 'acme', [ana(2)]); });
  expect(version()).toBe('2');
  expect(net.fetchMembers).toHaveBeenCalledTimes(1);
});
