// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { mountElement, newRoot, unmountAll } from '../tests/dom';
import { players } from '../tests/nativeFakes';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('expo-audio', async () => (await import('../tests/nativeFakes')).audioModule);
vi.mock('@react-native-menu/menu', async () => (await import('../tests/nativeFakes')).menuModule);
vi.mock('../ui/Toast', () => ({ toast: { erro: vi.fn() } }));
vi.mock('../ui/Icon', () => ({ Icon: () => null }));

import { VoiceAttachments } from './VoiceAttachments';

const voice = { id: 'v1', uri: 'file:///1.m4a', durationMs: 134_000 };
type Props = Parameters<typeof VoiceAttachments>[0];
const show = (props: Partial<Props> = {}) => mountElement(createElement(VoiceAttachments, {
  voices: [voice], busy: null, label: m.dictation_goes_as_audio(), onRetry: () => {}, onRemove: () => {}, onUndo: null, ...props }));
const labelled = (container: HTMLElement, label: string) => [...container.querySelectorAll<HTMLButtonElement>('button')]
  .find((node) => node.getAttribute('aria-label') === label || node.textContent === label);
const touch = (node: HTMLElement) => Math.min(...['minWidth', 'minHeight'].map((side) => Number.parseFloat(node.style[side as 'minWidth'])));

afterEach(unmountAll);

describe('linha da fala que não virou texto', () => {
  it('parada, diz para onde o áudio vai e transcreve de novo ou apaga, com alvos de 44 pontos', async () => {
    const onRetry = vi.fn();
    const onRemove = vi.fn();
    const container = await show({ onRetry, onRemove });
    expect(container.textContent).toBe(`2:14${m.dictation_goes_as_audio()}`);
    const retry = labelled(container, m.composer_transcrever_de_novo())!;
    expect(touch(retry)).toBeGreaterThanOrEqual(44);
    act(() => retry.click());
    expect(onRetry).toHaveBeenCalledOnce();
    act(() => labelled(container, m.dictation_remove_audio_n({ n: 1 }))!.click());
    expect(onRemove).toHaveBeenCalledExactlyOnceWith('v1');
  });

  it('repetir desligado não responde ao toque', async () => {
    const container = await show({ retryDisabled: true });
    expect(labelled(container, m.composer_transcrever_de_novo())!.disabled).toBe(true);
    expect(labelled(container, m.dictation_remove_audio_n({ n: 1 }))!.disabled).toBe(false);
  });

  it('o endereço mudou com a rota: o toque seguinte carrega pelo novo', async () => {
    const element = (uri: string) => createElement(VoiceAttachments, { voices: [{ ...voice, uri }], busy: null, label: '', onRetry: () => {}, onRemove: () => {}, onUndo: null });
    const { container, root } = newRoot();
    const press = () => act(() => labelled(container, m.anexos_tocar({ nome: m.native_media_section_audio({ n: 1 }) }))!.click());
    await act(async () => root.render(element('http://lan/1.m4a')));
    const player = players.at(-1)!;
    press();
    expect(player.source).toMatchObject({ uri: 'http://lan/1.m4a' });
    act(() => player.pause());
    await act(async () => root.render(element('https://tunel/1.m4a')));
    press();
    expect(player.source).toMatchObject({ uri: 'https://tunel/1.m4a' });
  });

  it('repetindo, o aviso toma o lugar do botão', async () => {
    const container = await show({ busy: m.dictation_retrying() });
    expect(container.textContent).toBe(`2:14loading${m.dictation_retrying()}`);
    expect(labelled(container, m.composer_transcrever_de_novo())).toBeUndefined();
  });

  it('apagada, sobra o Desfazer; sem nada a dizer, a linha some', async () => {
    const onUndo = vi.fn();
    const container = await show({ voices: [], onUndo });
    expect(container.textContent).toBe(`${m.dictation_audio_deleted()}${m.comum_desfazer()}`);
    const undo = labelled(container, m.comum_desfazer())!;
    expect(touch(undo)).toBeGreaterThanOrEqual(44);
    act(() => undo.click());
    expect(onUndo).toHaveBeenCalledOnce();
    expect((await show({ voices: [] })).textContent).toBe('');
  });
});
