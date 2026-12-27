// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { stored, fails, removeFile, relimpar } = vi.hoisted(() => ({
  stored: new Map<string, string>(), fails: { on: false }, removeFile: vi.fn(), relimpar: vi.fn(),
}));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(), relimparDitado: relimpar, fetchDictationOrganization: async () => 'unknown', registrarDiag: vi.fn(),
}));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({
  getString: (key: string) => stored.get(key), getBoolean: () => undefined, getNumber: () => undefined, remove: (key: string) => { stored.delete(key); },
  set: (key: string, value: string) => { if (fails.on) throw new Error('disco cheio'); stored.set(key, value); },
  getAllKeys: () => [...stored.keys()],
}) }));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
vi.mock('expo-file-system', () => {
  const join = (parts: (string | { uri: string })[]) => parts.map((p) => (typeof p === 'string' ? p : p.uri)).join('/');
  class Entry {
    readonly uri: string;
    readonly exists = true;
    constructor(...parts: (string | { uri: string })[]) { this.uri = join(parts); }
  }
  return { Directory: class extends Entry { create() {} list() { return []; } }, File: class extends Entry { delete() { removeFile(this.uri); } },
    FileMode: { ReadWrite: 'rw' }, Paths: { document: 'file:///doc' } };
});
vi.mock('expo-audio', async () => (await import('../../tests/nativeFakes')).audioModule);
vi.mock('@react-native-menu/menu', async () => (await import('../../tests/nativeFakes')).menuModule);
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../net/uploadFromDisk', () => ({ sendFromDisk: (uri: string) => ({ fromDisk: uri }), diskFileSize: async () => 4096 }));

import * as m from '@hangar/core/src/paraglide/messages';
import { _resetNewConversationForTests, useNewConversation } from '../../stores/newConversation';
import { savePending, usePendingDictations, type PendingDictation } from '../../stores/pendingDictations';
import { useServers } from '../../stores/servers';
import { _resetCarriedForTests, useDictatedField } from './useDictatedField';

const here = { id: 's1', label: 'A', baseUrl: 'https://a.test', token: 't' };
const other = { id: 's2', label: 'B', baseUrl: 'https://b.test', token: 't' };
const FILES: Record<string, string> = { a: 'file:///doc/draft-attachments/1-1.wav', b: 'file:///doc/draft-attachments/1-2.wav' };
const item = (id: string, serverId = 's1'): PendingDictation =>
  ({ id, screen: 'create', serverId, uri: FILES[id], name: 'ditado.wav', mime: 'audio/wav', durationMs: 3000, delivered: true });
const cursor = vi.fn();
let root: Root | null = null;
let hook!: ReturnType<typeof useDictatedField>;
async function mount(server = here) {
  root = createRoot(document.createElement('div'));
  function Probe() { hook = useDictatedField(server, cursor); return null; }
  await act(async () => { root!.render(createElement(Probe)); });
}
const unmount = async () => { await act(async () => { root?.unmount(); }); root = null; };
/** O ditado acabou: o texto entra no campo e o áudio dele fica guardado. */
const speak = (id: string, text: string, raw = `${text} cru`, serverId = 's1') => act(async () => {
  hook.add(text, { id, raw, applied: 'limpar', durationMs: 3000 });
  savePending([...usePendingDictations.getState().items, item(id, serverId)]);
});
const removedFiles = () => removeFile.mock.calls.map(([uri]) => uri);

beforeEach(() => {
  fails.on = false; stored.clear();
  removeFile.mockReset(); relimpar.mockReset(); cursor.mockReset();
  savePending([]);
  _resetCarriedForTests();
  _resetNewConversationForTests();
  useServers.setState({ servers: [here, other], activeId: 's1' });
});
afterEach(unmount);

describe('nova conversa: os áudios do ditado ficam no campo', () => {
  it('cada ditado vira uma pílula numerada, e o trecho do que toca fica marcado', async () => {
    await mount();
    await speak('a', 'Um.');
    await speak('b', 'Dois.');
    expect(hook.text).toBe('Um. Dois.');
    expect(hook.audios).toMatchObject([{ id: 'a', number: 1, uri: FILES.a }, { id: 'b', number: 2 }]);
    expect(hook.marks).toBeNull();
    await act(async () => hook.play('b'));
    expect(hook.marks!.map((x) => x.text)).toEqual(['Um. ', 'Dois.']);
    // O menu troca a versão do último ouvido.
    await act(async () => { hook.play('a'); });
    expect(hook.switchable?.id).toBe('a');
  });

  it('a tela que remonta mostra os mesmos áudios, trechos e versões', async () => {
    await mount();
    await speak('a', 'Um.');
    await unmount();
    await mount(other);
    expect(hook.audios).toHaveLength(1);
    expect(hook.switchable).toMatchObject({ id: 'a', applied: 'limpar', raw: 'Um. cru' });
    expect(removedFiles()).toEqual([]);
  });

  it('tirar áudio e texto só apaga o arquivo quando não dá mais para desfazer', async () => {
    await mount();
    await speak('a', 'Um.');
    await speak('b', 'Dois.');
    await act(async () => hook.remove('b', true, 2));
    expect(hook.text).toBe('Um.');
    expect(hook.audios.map((x) => x.id)).toEqual(['a']);
    expect(removedFiles()).toEqual([]);
    await act(async () => hook.undoRemove());
    expect(hook.text).toBe('Um. Dois.');
    expect(hook.audios.map((x) => x.id)).toEqual(['a', 'b']);
    await act(async () => hook.remove('b', true, 2));
    await act(async () => { hook.setText('Um. E mais'); });
    expect(hook.removed).toBeNull();
    expect(removedFiles()).toEqual([FILES.b]);
  });

  it('tirar só o áudio deixa o texto como digitado', async () => {
    await mount();
    await speak('a', 'Um.');
    await act(async () => hook.remove('a', false, null));
    expect(hook).toMatchObject({ text: 'Um.', audios: [], switchable: null, removed: { id: 'a', withText: false } });
    await unmount();
    expect(removedFiles()).toEqual([FILES.a]);
  });

  it('a versão Cru sai na hora; a outra é feita na máquina que transcreveu e troca só aquele trecho', async () => {
    await mount();
    await speak('a', 'Um.', 'hum um', 's2');
    await act(async () => { hook.setText('Um. Digitado'); });
    await act(async () => hook.changeVersion('a', 'cru'));
    expect(hook.text).toBe('hum um Digitado');
    expect(relimpar).not.toHaveBeenCalled();
    relimpar.mockResolvedValueOnce({ text: 'Um, em prosa.', estilo_aplicado: 'prosa' });
    await act(async () => hook.changeVersion('a', 'prosa'));
    expect(relimpar.mock.calls[0].slice(0, 3)).toEqual(['hum um', 'prosa', other]);
    expect(hook.text).toBe('Um, em prosa. Digitado');
    expect(cursor).toHaveBeenLastCalledWith('Um, em prosa.'.length);
  });

  it('trecho editado recusa a troca e não perde o que foi digitado', async () => {
    await mount();
    await speak('a', 'Um dois três.');
    await act(async () => { hook.setText('Um dois e meio três.'); });
    await act(async () => hook.changeVersion('a', 'cru'));
    expect(hook.text).toBe('Um dois e meio três.');
    expect(hook.error).toBe(m.native_dictation_draft_changed());
  });

  it('a versão que chega depois do envio não entra', async () => {
    await mount();
    await speak('a', 'Um.');
    let answer!: (value: { text: string }) => void;
    relimpar.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    let asked!: Promise<void>;
    await act(async () => { asked = hook.changeVersion('a', 'prosa'); });
    let sent!: ReturnType<typeof hook.take>;
    await act(async () => { sent = hook.take(); });
    await act(async () => { answer({ text: 'Tarde.' }); await asked; });
    expect(hook.text).toBe('Um.');
    expect(sent).toMatchObject({ text: 'Um.', dictated: { recordings: [{ id: 'a' }], dictations: [{ id: 'a' }], spans: { text: 'Um.' } } });
  });

  it('texto que não foi ao disco não entra no campo', async () => {
    await mount();
    await act(async () => { hook.setText('digitado'); });
    fails.on = true;
    let kept = true;
    await act(async () => { kept = hook.add('fala', { id: 'a', raw: 'fala', applied: 'cru' }); });
    expect(kept).toBe(false);
    expect(hook.text).toBe('digitado');
  });

  it('o áudio preso a uma criação incerta some do campo limpo e continua com o texto dele', async () => {
    await mount();
    await speak('a', 'Um.');
    const uncertain = { id: 'x', serverId: 's1', text: 'Um.', phase: 'create_unknown' as const, sessionName: null, body: { name: 'sess', cwd: '/repo' },
      dictated: { recordings: [{ id: 'a' }] } };
    await act(async () => useNewConversation.setState({ attempts: { s1: uncertain } }));
    expect(hook.audios).toHaveLength(1);
    await act(async () => hook.clear());
    expect(hook.audios).toEqual([]);
    expect(removedFiles()).toEqual([]);
  });
});
