// @vitest-environment node
import { describe, expect, it } from 'vitest';
import * as m from './paraglide/messages';
import { OUTSIDE_APPS, outsideApp, outsideAppCopy, outsideAppLink, outsideDeedText, outsidePhase, type OutsideAction, type OutsideAppsView } from './outsideApps';

const view = (part: Partial<OutsideAppsView>): OutsideAppsView => ({
  rev: 1, address: 'https://pc.acme.hangar.dev.br/mcp/apps', connect_ready: true, fault: false, window: null, requests: [], apps: [], ...part,
});
const window = (stage: 'waiting' | 'found' | 'linking' | 'linked' | 'declined') => ({ kind: 'muse', stage, expires_at: 1 });
const request = { id: 'r', code: '4821', name: 'Muse', returns_to: 'muse.ai' };

describe('apps de fora', () => {
  it('segue a ligação do começo ao fim', () => {
    expect(outsidePhase(view({ window: window('waiting') }), 'muse')).toBe('steps');
    expect(outsidePhase(view({ window: window('found') }), 'muse')).toBe('steps');
    expect(outsidePhase(view({ window: window('found'), requests: [request] }), 'muse')).toBe('allow');
    expect(outsidePhase(view({ window: window('linking') }), 'muse')).toBe('linking');
    expect(outsidePhase(view({ window: window('linked') }), 'muse')).toBe('done');
    expect(outsidePhase(view({ window: window('declined') }), 'muse')).toBe('declined');
  });

  it('a espera fechada, ou de outro app, acabou para este', () => {
    expect(outsidePhase(view({}), 'muse')).toBe('expired');
    expect(outsidePhase(view({ window: window('waiting') }), 'grok')).toBe('expired');
  });

  it('o pedido leva o endereço, e o link do Claude o leva codificado', () => {
    const address = 'https://pc.acme.hangar.dev.br/mcp/apps';
    for (const app of OUTSIDE_APPS) expect(outsideAppCopy(app, address)).toContain(address);
    expect(outsideAppLink(outsideApp('claude'), address)).toContain(encodeURIComponent(address));
    expect(outsideApp('desconhecido').kind).toBe('other');
  });

  it('o histórico diz sobre o que foi e o que falhou, e aceita a ação que não conhece', () => {
    const deed = { id: 1, at: 1, action: 'sent' as OutsideAction, target: 'api', ok: true };
    expect(outsideDeedText(deed)).toEqual({ title: m.outside_apps_did_sent(), detail: 'api' });
    expect(outsideDeedText({ ...deed, ok: false }).detail).toBe(`api · ${m.outside_apps_history_not_done()}`);
    expect(outsideDeedText({ ...deed, action: 'paused', target: undefined, ok: false }).detail).toBe(m.outside_apps_history_paused());
    expect(outsideDeedText({ ...deed, action: 'nova' as OutsideAction }).title).toBe(m.outside_apps_did_other());
  });
});
