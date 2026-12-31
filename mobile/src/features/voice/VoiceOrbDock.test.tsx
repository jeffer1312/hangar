// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({ keyboard: false, stop: vi.fn(), mute: vi.fn(), dismiss: vi.fn(), resolve: vi.fn() }));
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('react-native-keyboard-controller', () => ({ useKeyboardState: (pick: (s: { isVisible: boolean }) => unknown) => pick({ isVisible: h.keyboard }) }));
vi.mock('./liveVoiceStore', async () => {
  const { create } = await import('zustand');
  return { useLiveVoice: create(() => ({ open: false, view: { levels: { input: 0, output: 0 } }, stop: h.stop, toggleMute: h.mute, dismiss: h.dismiss, resolveUnfulfilled: h.resolve })) };
});

import { useLiveVoice } from './liveVoiceStore';
import { RootOrbDock, ScreenOrbDock } from './VoiceOrbDock';
import { useVoiceOrb } from './voiceOrbStore';

let host: HTMLDivElement;
let root: Root;
const blank = useVoiceOrb.getState();
beforeEach(() => {
  h.keyboard = false;
  vi.clearAllMocks();
  useVoiceOrb.setState({ ...blank, born: true, inCall: true, look: { form: 'idle', tone: 'plain', title: 'pode falar', detail: '' } });
  host = document.createElement('div');
  root = createRoot(host);
});
afterEach(() => { act(() => root.unmount()); act(() => { useLiveVoice.setState({ open: false }); }); });
const render = (component = ScreenOrbDock) => act(() => root.render(createElement(component)));
const button = (label: string) => host.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
const press = (label: string) => act(() => button(label)!.click());

it('tocar na orbe abre a folha; silenciar e encerrar ficam ao lado', () => {
  render();
  press(`${m.live_voice_open()}: pode falar`);
  expect(useLiveVoice.getState().open).toBe(true);
  press(m.live_voice_mute());
  expect(h.mute).toHaveBeenCalledOnce();
  press(m.live_voice_stop());
  expect(h.stop).toHaveBeenCalledOnce();
  expect(h.dismiss).not.toHaveBeenCalled();
});

it('o que não foi feito traz os dois botões do servidor; sem ação, só dispensar', () => {
  const item = { id: 7, text: 'a sessão continua aberta', action: 'Fechar agora', dismiss: 'Deixar aberta', session: null };
  act(() => useVoiceOrb.setState({ unfulfilled: item, look: { form: 'warn', tone: 'warn', title: 'nada', detail: item.text } }));
  render();
  expect(host.textContent).toContain(item.text);
  press('Fechar agora');
  expect(h.resolve).toHaveBeenLastCalledWith(7, true);
  press('Deixar aberta');
  expect(h.resolve).toHaveBeenLastCalledWith(7, false);
  act(() => useVoiceOrb.setState({ unfulfilled: { ...item, action: null } }));
  expect(button('Fechar agora')).toBeNull();
  expect(button('Deixar aberta')).not.toBeNull();
});

it('com o teclado aberto vira uma linha; no pé do app, não', () => {
  h.keyboard = true;
  render();
  expect(host.querySelector('[testid="voice-orb-compact"]')).not.toBeNull();
  expect(button(m.live_voice_stop())).not.toBeNull();
  render(RootOrbDock);
  expect(host.querySelector('[testid="voice-orb-dock"]')).not.toBeNull();
});

it('a falha que derrubou a chamada fica até ser fechada, sem microfone para silenciar', () => {
  act(() => useVoiceOrb.setState({ inCall: false, look: { form: 'warn', tone: 'error', title: 'caiu', detail: '' } }));
  render();
  expect(host.textContent).toContain('caiu');
  expect(button(m.live_voice_mute())).toBeNull();
  press(m.native_close());
  expect(h.dismiss).toHaveBeenCalledOnce();
  expect(h.stop).not.toHaveBeenCalled();
});

it('o ditado segura o microfone: o botão diz por que não muda', () => {
  act(() => useVoiceOrb.setState({ muted: true, muteHeld: true }));
  render();
  expect(button(m.native_live_voice_dictation_hold_short())!.disabled).toBe(true);
});
