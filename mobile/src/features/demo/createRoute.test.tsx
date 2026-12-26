// @vitest-environment happy-dom
import React, { type ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({ servers: [] as { baseUrl: string }[] }));
vi.mock('expo-router', () => ({ useRouter: () => ({}), useSegments: () => ['create'], useLocalSearchParams: () => ({}),
  Redirect: ({ href }: { href: string }) => <i data-redirect={href} /> }));
vi.mock('../../stores/servers', () => ({ useServers: (select: (s: { servers: typeof h.servers }) => unknown) => select({ servers: h.servers }) }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => children }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => children }));
vi.mock('../create/CreateSessionSheet', () => ({ CreateSessionSheet: () => <form /> }));

import CreateRoute from '../../../app/create';
import { DEMO_BASE_URL } from '../../net/demo';
import { mountElement, unmountAll } from '../../tests/dom';

afterEach(unmountAll);

it('na demonstração, a rota da nova conversa leva a Instalar', async () => {
  h.servers = [{ baseUrl: DEMO_BASE_URL }];
  const el = await mountElement(<CreateRoute />);
  expect(el.querySelector('[data-redirect]')?.getAttribute('data-redirect')).toBe('/install');
  expect(el.querySelector('form')).toBeNull();
});

it('com máquina de verdade, o formulário abre como sempre', async () => {
  h.servers = [{ baseUrl: 'http://pc.test:8765' }];
  const el = await mountElement(<CreateRoute />);
  expect(el.querySelector('form')).not.toBeNull();
  expect(el.querySelector('[data-redirect]')).toBeNull();
});
