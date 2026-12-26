// @vitest-environment happy-dom
import { act, createElement, useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { menuIn, players } from '../tests/nativeFakes';
import { mountElement, unmountAll } from '../tests/dom';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const toastErro = vi.hoisted(() => vi.fn());
vi.mock('expo-audio', async () => (await import('../tests/nativeFakes')).audioModule);
vi.mock('@react-native-menu/menu', async () => (await import('../tests/nativeFakes')).menuModule);
vi.mock('../ui/Toast', () => ({ toast: { erro: toastErro } }));
vi.mock('../ui/Icon', () => ({ Icon: () => null }));

import { DictationAudios, DictationRemoveCard, type DictationAudio, type TextVersion } from './DictationAudios';

const audio = (number: number, durationMs?: number): DictationAudio =>
  ({ id: `d${number}`, number, uri: `https://example.test/${number}.m4a`, durationMs });
const labelled = (container: HTMLElement, label: string) => [...container.querySelectorAll<HTMLButtonElement>('button')]
  .find((node) => node.getAttribute('aria-label') === label);
const nameOf = (number: number) => m.native_media_section_audio({ n: number });
const play = (container: HTMLElement, number: number) => labelled(container, m.anexos_tocar({ nome: nameOf(number) }));
const pause = (container: HTMLElement, number: number) => labelled(container, m.anexos_pausar({ nome: nameOf(number) }));

// Quem usa a linha guarda qual ditado toca.
function Row({ audios, version = null, versionNumber = null, onRemove = () => {} }: {
  audios: DictationAudio[]; version?: TextVersion | null; versionNumber?: number | null; onRemove?: (id: string) => void;
}) {
  const [playing, setPlaying] = useState<string | null>(null);
  return createElement('div', { 'data-playing': playing ?? '' }, createElement(DictationAudios, { audios, playing, disabled: false, version, versionNumber,
    onPlay: setPlaying, onStop: (id: string) => setPlaying((current) => (current === id ? null : current)), onRemove }));
}
const playingIn = (container: HTMLElement) => container.querySelector('[data-playing]')!.getAttribute('data-playing');

beforeEach(() => { players.length = 0; toastErro.mockClear(); });
afterEach(unmountAll);

describe('linha dos áudios do ditado', () => {
  it('um áudio só mostra a duração, sem número nem nome de arquivo, com alvos de 44 pontos', async () => {
    const onRemove = vi.fn();
    const container = await mountElement(createElement(Row, { audios: [audio(1, 62_000)], onRemove }));
    expect(container.textContent).toBe('1:02');
    const remove = labelled(container, m.dictation_remove_audio_n({ n: 1 }))!;
    expect(Number.parseFloat(remove.style.width)).toBeGreaterThanOrEqual(44);
    expect(Number.parseFloat(remove.style.height)).toBeGreaterThanOrEqual(44);
    expect(Number.parseFloat(play(container, 1)!.style.height)).toBeGreaterThanOrEqual(44);
    act(() => remove.click());
    expect(onRemove).toHaveBeenCalledExactlyOnceWith('d1');
  });

  it('com mais de um áudio cada um tem número, e só um toca por vez', async () => {
    const container = await mountElement(createElement(Row, { audios: [audio(1, 62_000), audio(3, 5_000)] }));
    expect(container.textContent).toBe('11:0230:05');
    await act(async () => play(container, 1)!.click());
    expect(players[0].source).toMatchObject({ uri: 'https://example.test/1.m4a' });
    expect(playingIn(container)).toBe('d1');
    await act(async () => play(container, 3)!.click());
    expect(playingIn(container)).toBe('d3');
    expect(players.map((player) => player.status.playing)).toEqual([false, true]);
    await act(async () => pause(container, 3)!.click());
    expect(playingIn(container)).toBe('');
  });

  it('áudio que não carrega solta o trecho e diz qual foi', async () => {
    const container = await mountElement(createElement(Row, { audios: [audio(1)] }));
    await act(async () => play(container, 1)!.click());
    await act(async () => players[0].update({ playing: false, error: '404' }));
    expect(playingIn(container)).toBe('');
    expect(toastErro).toHaveBeenCalledExactlyOnceWith(expect.stringContaining(nameOf(1)));
  });

  it('a versão do texto é um menu só, que diz de qual ditado é', async () => {
    const onPick = vi.fn();
    const version = { current: 'prosa', options: [{ value: 'cru', label: 'raw' }, { value: 'prosa', label: 'prose' }], busy: false, disabled: false, onPick };
    const container = await mountElement(createElement(Row, { audios: [audio(1), audio(2)], version, versionNumber: 2 }));
    const menu = menuIn(container, `${m.composer_ditado_versao()} · ${nameOf(2)}`)!;
    expect(menu.ids).toEqual(['cru', 'prosa']);
    expect(menu.current).toBe('prosa');
    act(() => menu.pick('prosa'));
    expect(onPick).not.toHaveBeenCalled();
    act(() => menu.pick('cru'));
    expect(onPick).toHaveBeenCalledExactlyOnceWith('cru');
  });
});

describe('confirmação de tirar', () => {
  it.each(['spoken', 'typed', null] as const)('trecho %s: o texto só pode sair quando dá para localizá-lo', async (text) => {
    const onRemove = vi.fn();
    const container = await mountElement(createElement(DictationRemoveCard, { number: null, text, onRemove, onCancel: () => {} }));
    const both = labelled(container, m.dictation_remove_both());
    if (text === null) expect(both).toBeUndefined();
    else act(() => both!.click());
    act(() => labelled(container, m.dictation_remove_audio_only())!.click());
    expect(onRemove.mock.calls).toEqual(text === null ? [[false]] : [[true], [false]]);
  });
});
