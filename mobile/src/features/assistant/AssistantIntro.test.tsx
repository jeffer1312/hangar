// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { AssistantIntegration } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

const stored = vi.hoisted(() => new Map<string, unknown>());
vi.mock('../../stores/prefs', () => ({ prefs: { getBoolean: (k: string) => stored.get(k), set: (k: string, v: unknown) => stored.set(k, v) } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../machines/parts', () => ({ Notice: ({ text }: { text: string }) => (text ? createElement('p', { role: 'alert' }, text) : null) }));

import { AssistantIntro, introSeen } from './AssistantIntro';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let root: Root;
let host: HTMLDivElement;
const onConnect = vi.fn();
const onClose = vi.fn();
const app = (id: string, name: string, logo: AssistantIntegration['logo'], status: AssistantIntegration['status'], readable = false): AssistantIntegration =>
  ({ id, name, logo, status, readable });

beforeEach(() => {
  stored.clear(); onConnect.mockReset(); onClose.mockReset();
  host = document.createElement('div'); root = createRoot(host);
});
afterEach(async () => { await act(async () => root.unmount()); });

// Abre na segunda tela, a dos apps.
async function openApps(apps: AssistantIntegration[] | null) {
  await act(async () => {
    root.render(createElement(AssistantIntro, { enabled: false, apps, onTurnOn: async () => {}, onConnect, onClose }));
  });
  const next = [...host.querySelectorAll('button')].find((b) => b.textContent === m.assistant_intro_next())!;
  await act(async () => next.click());
}
const labelled = (label: string) => host.querySelector(`[aria-label="${label}"]`);

it('a tela dos apps mostra o estado real de cada um; Conectar fecha a abertura e leva às integrações', async () => {
  await openApps([
    app('google-gmail', 'Gmail', 'gmail', 'auth_required'),
    app('google-calendar', 'Google Agenda', 'googlecalendar', 'not_connected'),
    app('slack', 'Slack', 'slack', 'connected', true),
    app('linear', 'Linear', null, 'connected', true),
  ]);
  expect(labelled(`Slack: ${m.assistant_apps_connected()}`)).not.toBeNull();
  expect(labelled(`Gmail: ${m.assistant_apps_connected()}`)).toBeNull();
  expect(labelled(`Gmail: ${m.assistant_apps_login()}`)?.tagName).toBe('BUTTON');
  expect(host.textContent).not.toContain('Linear');
  expect(host.textContent).not.toContain(m.assistant_intro_2_none());
  await act(async () => (labelled(`${m.assistant_apps_connect()} Google Agenda`) as HTMLButtonElement).click());
  expect(onConnect).toHaveBeenCalledTimes(1);
  expect(onClose).toHaveBeenCalledWith(false);
  expect(introSeen()).toBe(true);
});

it('conectado sem leitura não ganha ✓, e sem nenhum app lido a tela pede para conectar', async () => {
  await openApps([
    app('google-gmail', 'Gmail', 'gmail', 'connected', false),
    app('google-calendar', 'Google Agenda', 'googlecalendar', 'not_connected'),
    app('slack', 'Slack', 'slack', 'auth_required'),
  ]);
  expect(labelled(`Gmail: ${m.assistant_apps_connected()}`)).toBeNull();
  expect(host.textContent).toContain(m.assistant_apps_connected());
  expect(host.textContent).toContain(m.assistant_intro_2_none());
});

it('o app personalizado lido conta como leitura, mesmo fora das linhas do catálogo', async () => {
  await openApps([app('slack', 'Slack', 'slack', 'auth_required'), app('linear', 'Linear', null, 'connected', true)]);
  expect(host.textContent).not.toContain('Linear');
  expect(host.textContent).not.toContain(m.assistant_intro_2_none());
});

it('sem o estado ainda mostra uma linha neutra, sem ✓ nem ações', async () => {
  await openApps(null);
  expect(host.textContent).toContain(m.assistant_intro_2_loading());
  expect(host.textContent).not.toContain(m.assistant_apps_connected());
  expect(host.textContent).not.toContain(m.assistant_apps_connect());
});
