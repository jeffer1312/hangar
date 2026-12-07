// @vitest-environment happy-dom
import React, { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Alert } from 'react-native';
import { configureApi, telemetryUnanswered, type PendingTelemetry } from '@hangar/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const mocks = vi.hoisted(() => ({ fetch: vi.fn(), erro: vi.fn(), saved: vi.fn(), push: vi.fn() }));
vi.mock('expo-router', () => ({ router: { push: mocks.push } }));
vi.mock('../../net/telemetrySaved', () => ({ onTelemetrySaved: mocks.saved }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { erro: mocks.erro, ok: vi.fn() } }));
import { TelemetryNoticeHost } from './TelemetryNotice';
import { askTelemetry } from './startupQuestions';
import * as m from '@hangar/core/src/paraglide/messages';

const a = { id: 'tel-a', label: 'fixture-a', baseUrl: 'https://tel-a.test', token: 'secret-a' };
const b = { id: 'tel-b', label: 'fixture-b', baseUrl: 'https://tel-b.test', token: 'secret-b' };
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status, headers: { 'Content-Type': 'application/json' } });
const on = (notice?: boolean) => ({ consent: true, disabled_by: null, consent_scope: 3, enabled: true, ...(notice ? { notice: true } : {}) });
const noticed = (server: typeof a): PendingTelemetry => ({ server, shown: { consent: true, disabled_by: null, consent_scope: 3, enabled: true, notice: true } });
const puts = () => mocks.fetch.mock.calls.filter(([, init]) => init?.method === 'PUT').map(([url, init]) => [String(url), JSON.parse(init.body)]);
const button = (label: string) => el.querySelector(`[aria-label="${label}"]`) as HTMLButtonElement | null;
let root: Root;
let el: HTMLDivElement;

beforeEach(async () => {
  Object.values(mocks).forEach((fn) => fn.mockReset());
  configureApi({ getBaseUrl: () => 'https://wrong.test', getToken: () => 'wrong', origin: null, onUnauthorized: vi.fn(), createEventSource: vi.fn() });
  vi.stubGlobal('fetch', mocks.fetch);
  mocks.fetch.mockImplementation(async (_url, init) => json(init?.method === 'PUT' ? on() : on(true)));
  el = document.createElement('div'); document.body.appendChild(el); root = createRoot(el);
  await act(async () => root.render(<TelemetryNoticeHost />));
});
afterEach(async () => { await act(async () => root.unmount()); el.remove(); vi.unstubAllGlobals(); vi.restoreAllMocks(); });

describe('cartão da telemetria ligada pelo padrão', () => {
  it('entra na abertura só a máquina com notice, não a que já aceitou', async () => {
    mocks.fetch.mockImplementation(async (url) => json(String(url).startsWith(a.baseUrl) ? on(true) : on()));
    const offered = await telemetryUnanswered([a, b]);
    expect(offered.map(({ server }) => server.id)).toEqual([a.id]);
    expect(offered[0].shown.notice).toBe(true);
  });

  it('mostra o cartão no lugar da pergunta e "Entendi" grava o aceite em todas as máquinas', async () => {
    const alert = vi.spyOn(Alert, 'alert');
    expect(el.textContent).toBe('');
    let asked!: Promise<void>;
    await act(async () => { asked = askTelemetry([noticed(a), noticed(b)]); });
    expect(alert).not.toHaveBeenCalled();
    expect(el.textContent).toContain(m.telemetry_notice_title());
    expect(el.textContent).toContain(m.telemetry_notice_sends_failures());
    expect(el.textContent).toContain(m.telemetry_notice_never_identity());
    expect(el.textContent).toContain(m.telemetry_notice_machines({ machines: 'fixture-a, fixture-b' }));
    await act(async () => button(m.telemetry_notice_ok())!.click());
    await asked;
    await vi.waitFor(() => expect(puts()).toHaveLength(2));
    expect(puts()).toEqual([
      [`${a.baseUrl}/api/telemetry`, { consent: true, consent_scope: 3 }],
      [`${b.baseUrl}/api/telemetry`, { consent: true, consent_scope: 3 }],
    ]);
    expect(mocks.push).not.toHaveBeenCalled();
    expect(el.textContent).toBe('');
  });

  it('"Desligar nas Configurações" grava o aceite e abre a linha da telemetria da máquina', async () => {
    let asked!: Promise<void>;
    await act(async () => { asked = askTelemetry([noticed(a), noticed(b)]); });
    await act(async () => button(m.telemetry_notice_settings())!.click());
    await asked;
    await vi.waitFor(() => expect(puts()).toHaveLength(2));
    expect(puts().every(([, body]) => body.consent === true && body.consent_scope === 3)).toBe(true);
    expect(mocks.push).toHaveBeenCalledWith({ pathname: '/config/maquina', params: { id: a.id, view: 'maintenance', focus: 'telemetry' } });
  });

  it('falha ao gravar aparece no aviso de erro com a máquina', async () => {
    mocks.fetch.mockImplementation(async (url) => String(url).startsWith(b.baseUrl)
      ? json({ detail: { code: 'other_failure', params: {}, msg: 'fixture' } }, 500) : json(on()));
    let asked!: Promise<void>;
    await act(async () => { asked = askTelemetry([noticed(a), noticed(b)]); });
    await act(async () => button(m.telemetry_notice_ok())!.click());
    await asked;
    await vi.waitFor(() => expect(mocks.erro).toHaveBeenCalledWith(m.auto_report_save_failed({ machines: 'fixture-b' })));
  });

  it('máquina ainda sem resposta continua recebendo a pergunta, depois do cartão', async () => {
    const alert = vi.spyOn(Alert, 'alert');
    let asked!: Promise<void>;
    await act(async () => { asked = askTelemetry([noticed(a), { server: b, shown: { consent: null, disabled_by: null, consent_scope: 3, enabled: false } }]); });
    expect(el.textContent).toContain(m.telemetry_notice_machines({ machines: 'fixture-a' }));
    expect(alert).not.toHaveBeenCalled();
    await act(async () => button(m.telemetry_notice_ok())!.click());
    await vi.waitFor(() => expect(alert).toHaveBeenCalledTimes(1));
    expect(alert.mock.calls[0][1]).toBe(m.telemetry_b_question_body({ machines: 'fixture-b' }));
    alert.mock.calls[0][3]!.onDismiss!();
    await asked;
    expect(puts()).toEqual([[`${a.baseUrl}/api/telemetry`, { consent: true, consent_scope: 3 }]]);
  });
});
