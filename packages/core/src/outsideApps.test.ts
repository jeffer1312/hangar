// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import * as m from './paraglide/messages';
import {
  appLines, freshHistory, newOutsideWindow, OUTSIDE_APPS, olderHistory, outsideApp, outsideAppCopy, outsideAppLink, outsideDeedText, outsidePhase, outsideSessionLine, outsideSessionOpens, outsideStatusText, shownApp,
  type ConnectedApp, type OutsideAction, type OutsideAppsView, type OutsideDeed, type OutsideSessionState,
} from './outsideApps';

const view = (part: Partial<OutsideAppsView>): OutsideAppsView => ({
  rev: 1, address: 'https://pc.acme.hangar.dev.br/mcp/apps', fault: false, window: null, requests: [], apps: [], ...part,
});
const window = (stage: 'waiting' | 'found' | 'linking' | 'linked' | 'declined') => ({ id: 'minha', kind: 'muse', stage, expires_at: 1 });
const app = (id: string, kind: string, part: Partial<ConnectedApp> = {}): ConnectedApp =>
  ({ id, kind, name: '', address: `app:${id}`, last_seen: null, last_deed: null, notes: [], opened: [], ...part });
const request = { id: 'r', code: '4821', name: 'Muse', returns_to: 'muse.ai' };

describe('apps de fora', () => {
  it('segue a ligação do começo ao fim', () => {
    expect(outsidePhase(view({ window: window('waiting') }), 'minha')).toBe('steps');
    expect(outsidePhase(view({ window: window('found') }), 'minha')).toBe('steps');
    expect(outsidePhase(view({ window: window('found'), requests: [request] }), 'minha')).toBe('allow');
    expect(outsidePhase(view({ window: window('linking') }), 'minha')).toBe('linking');
    expect(outsidePhase(view({ window: window('linked') }), 'minha')).toBe('done');
    expect(outsidePhase(view({ window: window('declined') }), 'minha')).toBe('declined');
  });

  it('a janela fechada, ou a que outra tela abriu do mesmo app, acabou para esta', () => {
    expect(outsidePhase(view({}), 'minha')).toBe('expired');
    expect(outsidePhase(view({ window: window('linked') }), 'outra')).toBe('expired');
  });

  it('cada janela tem um id próprio, também sem o gerador do aparelho', () => {
    const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
    expect(newOutsideWindow()).toMatch(uuid);
    vi.stubGlobal('crypto', undefined);
    const ids = [newOutsideWindow(), newOutsideWindow()];
    vi.unstubAllGlobals();
    for (const id of ids) expect(id).toMatch(uuid);
    expect(ids[0]).not.toBe(ids[1]);
  });

  it('ao lado do app, achar o Hangar vale mais que esperar por ele', () => {
    expect(outsideStatusText('Muse', null, true, true)).toBe(m.outside_apps_state_missing());
    expect(outsideStatusText('Muse', 'steps', false, false)).toBe(m.outside_apps_state_missing());
    expect(outsideStatusText('Muse', 'steps', true, false)).toBe(m.outside_apps_step_waiting({ app: 'Muse' }));
    expect(outsideStatusText('Muse', 'steps', true, true)).toBe(m.outside_apps_step_found({ app: 'Muse' }));
    expect(outsideStatusText('Muse', 'allow', true, true)).toBe(m.outside_apps_state_asking());
    expect(outsideStatusText('Muse', 'expired', true, true)).toBe(m.outside_apps_state_missing());
  });

  it('a sessão que não se sabe onde está não se diz fechada, e como a fechada não se abre', () => {
    const session = (state: OutsideSessionState) => ({ session: 'api', at: 1, state, delivered: false });
    expect(outsideSessionLine('Muse', session('unknown'))).toBe(m.outside_apps_session_unknown({ app: 'Muse' }));
    expect(outsideSessionLine('Muse', session('closed'))).toBe(m.outside_apps_session_closed({ app: 'Muse' }));
    const states: OutsideSessionState[] = ['working', 'asking', 'done', 'elsewhere', 'closed', 'unknown'];
    expect(states.filter((state) => outsideSessionOpens(session(state)))).toEqual(['working', 'asking', 'done', 'elsewhere']);
  });

  it('sem ninguém conectado, uma linha por app, na ordem do catálogo', () => {
    expect(appLines(view({})).map((line) => [line.entry.kind, line.app])).toEqual(OUTSIDE_APPS.map((one) => [one.kind, null]));
  });

  it('o conectado toma a linha dele, e "Outro app" mostra cada um e segue oferecendo mais um', () => {
    const lines = appLines(view({ apps: [app('a', 'claude'), app('b', 'other', { name: 'Cursor' }), app('c', 'other', { name: 'Zed' })] }));
    expect(lines.map((line) => line.name)).toEqual(['Muse', 'ChatGPT', 'Claude', 'Grok Bot', 'Cursor', 'Zed', m.outside_apps_other()]);
    expect(lines.filter((line) => line.app).map((line) => line.key)).toEqual(['a', 'b', 'c']);
  });

  it('o cartão é o do escolhido; sem ele, o do usado por último', () => {
    const now = view({ apps: [app('a', 'muse', { last_seen: 10 }), app('b', 'claude', { last_seen: 20 }), app('c', 'grok')] });
    expect(shownApp(now, 'a')?.id).toBe('a');
    expect(shownApp(now, 'sumiu')?.id).toBe('b');
    expect(shownApp(view({}), null)).toBeNull();
  });

  it('a leitura nova do histórico guarda as páginas abertas, e o que saiu do servidor sai da lista', () => {
    const deed = (id: number): OutsideDeed => ({ id, at: 0, action: 'sent', ok: true });
    const ids = (items: readonly OutsideDeed[]) => items.map((one) => one.id);
    const known = { items: [deed(4), deed(3), deed(2)], more: true };
    const fresh = freshHistory(known, { items: [deed(5), deed(4)], more: true });
    expect([ids(fresh.items), fresh.more]).toEqual([[5, 4, 3, 2], true]);
    expect(ids(freshHistory(known, { items: [deed(5), deed(4)], more: false }).items)).toEqual([5, 4]);
    expect(freshHistory(known, { items: [], more: false })).toEqual({ items: [], more: false });
    const older = olderHistory(known, { items: [deed(2), deed(1)], more: false });
    expect([ids(older.items), older.more]).toEqual([[4, 3, 2, 1], false]);
  });

  it('o pedido leva o endereço, e o link do Claude o leva codificado', () => {
    const address = 'https://pc.acme.hangar.dev.br/mcp/apps';
    for (const app of OUTSIDE_APPS) expect(outsideAppCopy(app, address)).toContain(address);
    expect(outsideAppLink(outsideApp('claude'), address)).toContain(encodeURIComponent(address));
    expect(outsideApp('desconhecido').kind).toBe('other');
  });

  it('o link do Muse abre o app: a página inicial do site o iPhone deixa no navegador', () => {
    expect(new URL(outsideAppLink(outsideApp('muse'), '')).pathname).toBe('/chat');
  });

  it('o histórico diz sobre o que foi e o que falhou, e aceita a ação que não conhece', () => {
    const deed = { id: 1, at: 1, action: 'sent' as OutsideAction, target: 'api', ok: true };
    expect(outsideDeedText(deed)).toEqual({ title: m.outside_apps_did_sent(), detail: 'api' });
    expect(outsideDeedText({ ...deed, ok: false }).detail).toBe(`api · ${m.outside_apps_history_not_done()}`);
    expect(outsideDeedText({ ...deed, action: 'paused', target: undefined, ok: false }).detail).toBe(m.outside_apps_history_paused());
    expect(outsideDeedText({ ...deed, action: 'nova' as OutsideAction }).title).toBe(m.outside_apps_did_other());
  });
});
