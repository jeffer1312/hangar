/**
 * @vitest-environment happy-dom
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import React, { act } from 'react';
import { createRoot } from 'react-dom/client';
import type { RecordingStatus } from 'expo-audio';
import { configureDiag, type EventoDiag } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

const environment = vi.hoisted(() => ({ os: 'android', version: 35, runtime: 'native-3' }));
vi.mock('expo-updates', () => ({ get runtimeVersion() { return environment.runtime; } }));

const recordDiagnostic = vi.fn<(event: EventoDiag, destination?: string) => void>();

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { fakeRec, createRecorder, requestPermission, setAudioMode, appState, recorderStatus, removeStatusListener } = vi.hoisted(() => {
  const fakeRec: {
    uri: string | null;
    stop: ReturnType<typeof vi.fn>;
    prepareToRecordAsync: ReturnType<typeof vi.fn>;
    record: ReturnType<typeof vi.fn>;
    getStatus: ReturnType<typeof vi.fn>;
    release: ReturnType<typeof vi.fn>;
    addListener: ReturnType<typeof vi.fn>;
  } = {
    uri: 'file://fake.m4a',
    stop: vi.fn(async () => {}),
    prepareToRecordAsync: vi.fn(async () => {}),
    record: vi.fn(() => {}),
    getStatus: vi.fn(() => ({ metering: -160 })),
    release: vi.fn(),
    addListener: vi.fn(),
  };
  return {
    fakeRec,
    createRecorder: vi.fn(function () { return fakeRec; }),
    requestPermission: vi.fn(async () => ({ granted: true })),
    setAudioMode: vi.fn(async () => {}),
    appState: { currentState: 'active', listener: null as ((next: string) => void) | null },
    recorderStatus: { listener: null as ((status: RecordingStatus) => void) | null },
    removeStatusListener: vi.fn(),
  };
});

const sessionHold = vi.hoisted(() => ({
  startsPlaying: true,
  created: [] as { source: unknown; options: unknown; player: { loop: boolean; volume: number; play: () => void; release: () => void } }[],
}));

// O WAV que o gravador do iPhone escreve: dados a partir do byte 4096, 32 bytes por ms gravado.
const wavFile = vi.hoisted(() => ({ writtenMs: 0, opened: 0, closed: 0 }));
vi.mock('expo-file-system', () => ({
  FileMode: { ReadOnly: 'r' },
  File: class {
    constructor(readonly uri: string) {}
    get size() { return 4096; }
    open() {
      wavFile.opened++;
      const header = new Uint8Array(4096);
      header.set([...'RIFF'].map((c) => c.charCodeAt(0)), 0);
      header.set([...'WAVE'].map((c) => c.charCodeAt(0)), 8);
      header.set([...'FLLR'].map((c) => c.charCodeAt(0)), 12);
      header.set([4096 - 28, 0, 0, 0], 16);
      header.set([...'data'].map((c) => c.charCodeAt(0)), 4088);
      let offset = 0;
      return {
        get size() { return 4096 + wavFile.writtenMs * 32; },
        set offset(value: number) { offset = value; },
        get offset() { return offset; },
        readBytes(length: number) {
          const total = 4096 + wavFile.writtenMs * 32;
          const out = new Uint8Array(Math.max(0, Math.min(length, total - offset)));
          out.set(header.slice(offset, offset + out.length));
          offset += out.length;
          return out;
        },
        close() { wavFile.closed++; },
      };
    }
  },
}));

const { transcribePiece, patchConfig, vibrate } = vi.hoisted(() => ({ transcribePiece: vi.fn(), patchConfig: vi.fn(), vibrate: vi.fn(async () => {}) }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), transcribePiece, patchConfigForServer: (_server: unknown, fields: unknown) => patchConfig(fields) }));
vi.mock('expo-haptics', () => ({ notificationAsync: vibrate, NotificationFeedbackType: { Warning: 'warning' } }));

vi.mock('expo-audio', () => ({
  AudioModule: { AudioRecorder: createRecorder },
  IOSOutputFormat: { LINEARPCM: 'lpcm' },
  AudioQuality: { MAX: 127 },
  RecordingPresets: { HIGH_QUALITY: { extension: '.m4a', android: { outputFormat: 'mpeg4', audioEncoder: 'aac' } } },
  requestRecordingPermissionsAsync: requestPermission,
  requestNotificationPermissionsAsync: vi.fn(async () => ({ granted: true })),
  setAudioModeAsync: setAudioMode,
  createAudioPlayer: (source: unknown, options: unknown) => {
    const player = {
      loop: false, volume: 1, play: vi.fn(), release: vi.fn(),
      addListener: vi.fn((_event: string, listener: (status: { playing: boolean; error: string | null }) => void) => {
        if (sessionHold.startsPlaying) queueMicrotask(() => listener({ playing: true, error: null }));
        return { remove: () => {} };
      }),
    };
    sessionHold.created.push({ source, options, player });
    return player;
  },
}));

const { toastAviso, toastErro } = vi.hoisted(() => ({ toastAviso: vi.fn(), toastErro: vi.fn() }));
vi.mock('../../ui/Toast', () => ({ toast: { aviso: toastAviso, erro: toastErro } }));

vi.mock('react-native', async () => {
  const actual = (await vi.importActual<typeof import('../../__mocks__/react-native')>('../../__mocks__/react-native')) as Record<string, unknown>;
  return {
    ...actual,
    Platform: { get OS() { return environment.os; }, get Version() { return environment.version; } },
    AppState: {
      addEventListener: vi.fn((_event: string, listener: (next: string) => void) => {
        appState.listener = listener;
        return { remove: () => { appState.listener = null; } };
      }),
      get currentState() { return appState.currentState; },
    },
  };
});

import { requestNotificationPermissionsAsync } from 'expo-audio';
import { useDitado, type RecordingStop } from './useDitado';
import { dictationStyleStore } from './ditadoEstiloStore';
import { setLiveVoiceAudioActive, useVoiceAudioState } from '../voice/audioSession';
import type { MotivoFim, Server } from '@hangar/core';
import type { PiecesHandle } from './livePieces';

// A máquina da conversa quando o teste não diz outra.
const defaultServer: Server = { id: 'srv-default', label: 'Padrão', baseUrl: 'https://default.test', token: 't' };
const defaultStyleStore = dictationStyleStore(defaultServer);

function mountHook(opts: { onFim: (f: File, m: MotivoFim, uri: string, stop?: RecordingStop, pieces?: PiecesHandle | null) => void;
  onErroParada?: (e: Error) => void; onStart?: (audio: { uri: string; name: string; mime: string }) => void; onLeftover?: (audio: { uri: string; name: string; mime: string }) => void;
  server?: Server | null; pieces?: boolean; handsFree?: boolean }) {
  let renders = 0;
  let hook: ReturnType<typeof useDitado> | null = null;
  function Comp(p: typeof opts) {
    renders++;
    hook = useDitado({ server: defaultServer, ...p });
    return null;
  }
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root = createRoot(container);
  return {
    renderCount: () => renders,
    // monta e atualiza hook via render
    mount: async (props: typeof opts) => {
      await act(async () => {
        root.render(React.createElement(Comp, props));
      });
      if (!hook) throw new Error('hook not mounted');
    },
    getHook: () => {
      if (!hook) throw new Error('hook not mounted');
      return hook;
    },
    unmount: async () => {
      await act(async () => {
        root.unmount();
      });
      container.remove();
    },
  };
}

beforeEach(() => {
  useVoiceAudioState.setState({ voiceActive: false, dictations: 0 });
  vi.useFakeTimers();
  recordDiagnostic.mockClear();
  configureDiag({ registrar: recordDiagnostic, novoReq: () => '' });
  // Sem servidor no teste: a releitura real do teto falharia e registraria diagnóstico.
  defaultStyleStore.setState({ refreshCeiling: async () => {} });
  document.body.innerHTML = '';
  environment.os = 'android';
  environment.version = 35;
  environment.runtime = 'native-3';
  vi.mocked(requestNotificationPermissionsAsync).mockReset().mockResolvedValue({ granted: true } as never);
  appState.currentState = 'active';
  appState.listener = null;
  createRecorder.mockClear();
  requestPermission.mockReset().mockResolvedValue({ granted: true });
  setAudioMode.mockReset().mockResolvedValue(undefined);
  recorderStatus.listener = null;
  removeStatusListener.mockClear();
  sessionHold.created.length = 0;
  sessionHold.startsPlaying = true;
  fakeRec.uri = 'file://fake.m4a';
  fakeRec.stop = vi.fn(async () => { emitRecordingStatus(); });
  fakeRec.prepareToRecordAsync = vi.fn(async () => {});
  fakeRec.record = vi.fn(() => {});
  fakeRec.getStatus = vi.fn(() => ({ metering: -160 }));
  fakeRec.release = vi.fn();
  fakeRec.addListener = vi.fn((_event: string, listener: (status: RecordingStatus) => void) => {
    recorderStatus.listener = listener;
    return { remove: () => { removeStatusListener(); recorderStatus.listener = null; } };
  });
  vi.stubGlobal('fetch', vi.fn(async () => ({ blob: async () => new Blob(['audio'], { type: 'audio/m4a' }) } as unknown as Response)));
});

afterEach(async () => {
  document.body.innerHTML = '';
  vi.unstubAllGlobals();
  configureDiag({ registrar: () => {}, novoReq: () => '' });
  vi.clearAllTimers();
  vi.useRealTimers();
  expect(useVoiceAudioState.getState().dictations).toBe(0);
  useVoiceAudioState.setState({ voiceActive: false, dictations: 0 });
});

function changeAppState(next: string) {
  appState.currentState = next;
  appState.listener?.(next);
}

function emitRecordingStatus(status: Partial<RecordingStatus> = {}) {
  recorderStatus.listener?.({
    id: 'fake', isFinished: true, hasError: false, error: null, url: fakeRec.uri, ...status,
  });
}

describe('useDitado — coexistência com voz ao vivo', () => {
  it.each(['denied', 'permission', 'mode', 'record'] as const)('libera o áudio depois da falha em %s', async (failure) => {
    const error = new Error(failure === 'denied' ? 'permission_denied' : 'áudio indisponível');
    requestPermission.mockImplementationOnce(async () => {
      expect(useVoiceAudioState.getState().dictations).toBe(1);
      if (failure === 'permission') throw error;
      return { granted: failure !== 'denied' };
    });
    if (failure === 'mode') setAudioMode.mockRejectedValueOnce(error);
    if (failure === 'record') fakeRec.record.mockImplementationOnce(() => { throw error; });
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await expect(h.getHook().iniciar()).rejects.toThrow(error.message); });
    expect(useVoiceAudioState.getState().dictations).toBe(0);
    expect(onFim).not.toHaveBeenCalled();
    await h.unmount();
    expect(useVoiceAudioState.getState().dictations).toBe(0);
  });

  it('avisa início e fim do ditado sem encerrar a chamada já ativa', async () => {
    setLiveVoiceAudioActive(true);
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    expect(useVoiceAudioState.getState()).toEqual({ voiceActive: true, dictations: 1 });
    await act(async () => { await h.getHook().parar('botao'); });
    expect(useVoiceAudioState.getState()).toEqual({ voiceActive: true, dictations: 0 });
    expect(onFim).toHaveBeenCalledTimes(1);
    await h.unmount();
  });
});

describe('useDitado — parar() propaga falha via onErroParada', () => {
  it('stop() rejeita → onErroParada é chamado e onFim não', async () => {
    const onFim = vi.fn();
    const onErroParada = vi.fn();
    const h = mountHook({ onFim, onErroParada });
    await h.mount({ onFim, onErroParada });
    await act(async () => {
      await h.getHook().iniciar();
    });

    const erro = new Error('mic falhou');
    fakeRec.stop = vi.fn(async () => {
      throw erro;
    });

    await act(async () => {
      await h.getHook().parar('botao');
    });

    expect(onErroParada).toHaveBeenCalledTimes(1);
    expect(onErroParada.mock.calls[0][0]).toBe(erro);
    expect(onFim).not.toHaveBeenCalled();

    await h.unmount();
  });

  it('uri nulo → onErroParada é chamado e onFim não', async () => {
    const onFim = vi.fn();
    const onErroParada = vi.fn();
    const h = mountHook({ onFim, onErroParada });
    await h.mount({ onFim, onErroParada });
    await act(async () => {
      await h.getHook().iniciar();
    });

    fakeRec.uri = null;
    fakeRec.stop = vi.fn(async () => { emitRecordingStatus(); });

    await act(async () => {
      await h.getHook().parar('botao');
    });

    expect(onErroParada).toHaveBeenCalledTimes(1);
    expect(onErroParada.mock.calls[0][0].message).toBe('ditado_parada_falhou');
    expect(onFim).not.toHaveBeenCalled();

    await h.unmount();
  });

  it('parar com sucesso chama onFim e não chama onErroParada', async () => {
    const onFim = vi.fn();
    const onErroParada = vi.fn();
    const h = mountHook({ onFim, onErroParada });
    await h.mount({ onFim, onErroParada });
    await act(async () => {
      await h.getHook().iniciar();
    });

    fakeRec.uri = 'file://fake.m4a';
    fakeRec.stop = vi.fn(async () => { emitRecordingStatus(); });

    await act(async () => {
      await h.getHook().parar('botao');
    });

    expect(onFim).toHaveBeenCalledTimes(1);
    expect(onErroParada).not.toHaveBeenCalled();
    const [file, motivo, uri] = onFim.mock.calls[0];
    expect(file).toBeInstanceOf(File);
    expect(motivo).toBe('botao');
    expect(uri).toBe('file://fake.m4a');
    expect(fakeRec.release).toHaveBeenCalledTimes(1);
    expect(removeStatusListener).toHaveBeenCalledTimes(1);

    await h.unmount();
  });

  it('sobrevive a re-render com onErroParada inline (bloqueador 2)', async () => {
    const onFim = vi.fn();
    const onErro = vi.fn();
    const h = mountHook({ onFim, onErroParada: (e) => onErro(e) });
    await h.mount({ onFim, onErroParada: (e) => onErro(e) });
    await act(async () => {
      await h.getHook().iniciar();
    });
    // Atualizar o texto no Composer também pode trocar o callback inline.
    await h.mount({ onFim, onErroParada: (e) => onErro(e) });
    await act(async () => {
      await h.getHook().parar('botao');
    });
    expect(onFim).toHaveBeenCalledTimes(1);
    expect(onErro).not.toHaveBeenCalled();
    await h.unmount();
  });
});

describe('useDitado — interrupção e origem da gravação', () => {
  it('bloqueia preparação dupla e conserva o callback capturado antes da permissão', async () => {
    const permission = Promise.withResolvers<{ granted: boolean }>();
    requestPermission.mockReturnValue(permission.promise);
    const original = vi.fn();
    const replacement = vi.fn();
    const h = mountHook({ onFim: original });
    await h.mount({ onFim: original });
    let starting!: Promise<void>;
    await act(async () => {
      starting = h.getHook().iniciar();
      await h.getHook().iniciar();
    });
    expect(requestPermission).toHaveBeenCalledTimes(1);
    expect(useVoiceAudioState.getState().dictations).toBe(1);
    expect(createRecorder).not.toHaveBeenCalled();
    await h.mount({ onFim: replacement });
    await act(async () => {
      permission.resolve({ granted: true });
      await starting;
      await h.getHook().parar('botao');
    });
    expect(createRecorder).toHaveBeenCalledTimes(1);
    expect(fakeRec.prepareToRecordAsync).toHaveBeenCalledTimes(1);
    expect(original).toHaveBeenCalledTimes(1);
    expect(replacement).not.toHaveBeenCalled();
    await h.unmount();
  });

  it('permite o primeiro ditado após inactive transitório do pedido de permissão', async () => {
    const permission = Promise.withResolvers<{ granted: boolean }>();
    requestPermission.mockReturnValue(permission.promise);
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    let starting!: Promise<void>;
    await act(async () => {
      starting = h.getHook().iniciar();
      changeAppState('inactive');
      changeAppState('active');
      permission.resolve({ granted: true });
      await starting;
    });
    expect(fakeRec.record).toHaveBeenCalledTimes(1);
    await act(async () => { await h.getHook().parar('botao'); });
    expect(onFim).toHaveBeenCalledTimes(1);
    await h.unmount();
  });

  it.each([
    ['permission', 'unmount'], ['permission', 'cancel'],
    ['mode', 'unmount'], ['mode', 'cancel'],
    ['prepare', 'background'], ['prepare', 'unmount'], ['prepare', 'inactive'], ['prepare', 'cancel'],
  ] as const)('cancela início pendente em %s após %s', async (stage, interruption) => {
    const permission = Promise.withResolvers<{ granted: boolean }>();
    const preparation = Promise.withResolvers<void>();
    if (stage === 'permission') requestPermission.mockReturnValue(permission.promise);
    else if (stage === 'mode') setAudioMode.mockReturnValue(preparation.promise);
    else fakeRec.prepareToRecordAsync.mockReturnValue(preparation.promise);
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    let starting!: Promise<void>;
    await act(async () => { starting = h.getHook().iniciar(); });
    if (stage === 'prepare') expect(fakeRec.prepareToRecordAsync).toHaveBeenCalledTimes(1);
    expect(useVoiceAudioState.getState().dictations).toBe(1);
    if (interruption === 'unmount') await h.unmount();
    else if (interruption === 'cancel') await act(async () => { await h.getHook().parar('botao'); });
    else await act(async () => {
      changeAppState(interruption === 'inactive' ? 'inactive' : 'background');
      changeAppState('active');
    });
    expect(useVoiceAudioState.getState().dictations).toBe(1);
    expect(fakeRec.release).not.toHaveBeenCalled();
    await act(async () => {
      permission.resolve({ granted: true });
      preparation.resolve();
      await starting;
    });
    expect(fakeRec.record).not.toHaveBeenCalled();
    expect(fakeRec.stop).not.toHaveBeenCalled();
    expect(onFim).not.toHaveBeenCalled();
    expect(fakeRec.release).toHaveBeenCalledTimes(stage === 'prepare' ? 1 : 0);
    expect(useVoiceAudioState.getState().dictations).toBe(0);
    if (interruption !== 'unmount') {
      await act(async () => {
        await h.getHook().iniciar();
        await h.getHook().parar('botao');
      });
      expect(fakeRec.record).toHaveBeenCalledTimes(1);
      await h.unmount();
    }
  });

  it.each([
    ['Android', 'background'], ['iOS', 'inactive'],
  ] as const)('%s: permissão resolvida antes do active inicia o primeiro ditado', async (_platform, suspended) => {
    const permission = Promise.withResolvers<{ granted: boolean }>();
    requestPermission.mockReturnValue(permission.promise);
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    let starting!: Promise<void>;
    await act(async () => {
      starting = h.getHook().iniciar();
      changeAppState(suspended);
      permission.resolve({ granted: true });
      await starting;
    });
    expect(fakeRec.record).toHaveBeenCalledTimes(1);
    expect(h.getHook().gravando).toBe(true);
    await act(async () => {
      changeAppState('active');
      await h.getHook().parar('botao');
    });
    expect(onFim).toHaveBeenCalledTimes(1);
    expect(onFim.mock.calls[0]?.[1]).toBe('botao');
    await h.unmount();
  });

  it('propaga falha de preparação, libera o objeto e permite outro início', async () => {
    const erro = new Error('prepare falhou');
    fakeRec.prepareToRecordAsync.mockRejectedValueOnce(erro);
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => {
      await expect(h.getHook().iniciar()).rejects.toBe(erro);
    });
    expect(h.getHook().gravando).toBe(false);
    expect(fakeRec.record).not.toHaveBeenCalled();
    expect(fakeRec.release).toHaveBeenCalledTimes(1);
    await act(async () => {
      await h.getHook().iniciar();
      await h.getHook().parar('botao');
    });
    expect(fakeRec.record).toHaveBeenCalledTimes(1);
    await h.unmount();
  });

  it('desmontar aguarda a parada e leitura do áudio antes de liberar o recorder', async () => {
    const stop = Promise.withResolvers<void>();
    const delivered = Promise.withResolvers<void>();
    fakeRec.stop.mockReturnValue(stop.promise);
    const onFim = vi.fn(() => {
      expect(fakeRec.release).not.toHaveBeenCalled();
      delivered.resolve();
    });
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    const beforeStop = Date.now();
    await h.unmount();
    const stopped = Date.now();
    expect(fakeRec.stop).toHaveBeenCalledTimes(1);
    expect(fakeRec.release).not.toHaveBeenCalled();
    expect(useVoiceAudioState.getState().dictations).toBe(1);
    await act(async () => {
      stop.resolve();
      emitRecordingStatus();
      await delivered.promise;
    });
    expect(onFim.mock.calls[0]).toEqual([expect.any(File), 'escondeu', 'file://fake.m4a', { stoppedAt: expect.any(Number), fileAt: expect.any(Number), durationMs: expect.any(Number) }, null]);
    // A parada e o arquivo pronto: `dictation.client_timing` mede entre os dois, como o nativo mede o WAV.
    const { stoppedAt, fileAt } = (onFim.mock.calls[0] as unknown[])[3] as { stoppedAt: number; fileAt: number };
    expect(stoppedAt >= beforeStop && stoppedAt <= stopped).toBe(true);
    expect(fileAt >= stoppedAt && fileAt <= Date.now()).toBe(true);
    expect(fakeRec.release).toHaveBeenCalledTimes(1);

  });

  it('não reinicia nem para duas vezes durante a parada e leitura do áudio', async () => {
    const stop = Promise.withResolvers<void>();
    const audio = Promise.withResolvers<Blob>();
    fakeRec.stop.mockReturnValue(stop.promise);
    vi.stubGlobal('fetch', vi.fn(async () => ({ blob: () => audio.promise })));
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    let ending!: Promise<void>;
    await act(async () => {
      ending = h.getHook().parar('silencio');
      expect(h.getHook().parar('escondeu')).toBe(ending);
      await h.getHook().iniciar();
    });
    expect(fakeRec.record).toHaveBeenCalledTimes(1);
    expect(h.getHook().gravando).toBe(true);
    await act(async () => {
      stop.resolve();
      emitRecordingStatus();
      await h.getHook().iniciar();
    });
    expect(fakeRec.record).toHaveBeenCalledTimes(1);
    expect(fakeRec.release).not.toHaveBeenCalled();
    expect(useVoiceAudioState.getState().dictations).toBe(1);
    expect(h.getHook().gravando).toBe(true);
    await act(async () => {
      audio.resolve(new Blob(['audio']));
      await ending;
    });
    expect(onFim).toHaveBeenCalledTimes(1);
    expect(onFim.mock.calls[0]?.[1]).toBe('escondeu');
    expect(fakeRec.stop).toHaveBeenCalledTimes(1);
    expect(h.getHook().gravando).toBe(false);
    await h.unmount();
  });

  it('aguarda o evento nativo quando stop resolve e depois recebe hasError', async () => {
    fakeRec.stop = vi.fn(async () => {});
    const onFim = vi.fn();
    const onErroParada = vi.fn();
    const h = mountHook({ onFim, onErroParada });
    await h.mount({ onFim, onErroParada });
    await act(async () => { await h.getHook().iniciar(); });
    let ending!: Promise<void>;
    await act(async () => { ending = h.getHook().parar('botao'); });
    expect(onFim).not.toHaveBeenCalled();
    expect(fakeRec.release).not.toHaveBeenCalled();
    await act(async () => {
      emitRecordingStatus({ hasError: true, error: 'stop nativo falhou', url: null });
      await ending;
    });
    expect(onFim).not.toHaveBeenCalled();
    expect(onErroParada).toHaveBeenCalledTimes(1);
    expect(onErroParada.mock.calls[0][0].message).toBe(m.composer_falha_gravacao());
    expect(recordDiagnostic).toHaveBeenCalledExactlyOnceWith({ evento: 'dictation.recording_failed', nivel: 'erro',
      codigo: 'recording_error', detalhe: 'stop nativo falhou' }, undefined);
    expect(fetch).not.toHaveBeenCalled();
    expect(removeStatusListener).toHaveBeenCalledTimes(1);
    expect(fakeRec.release).toHaveBeenCalledTimes(1);
    await h.unmount();
  });

  it('falha nativa durante a gravação interrompe e informa o erro sem entregar áudio', async () => {
    const onFim = vi.fn();
    const onErroParada = vi.fn();
    const h = mountHook({ onFim, onErroParada });
    await h.mount({ onFim, onErroParada });
    await act(async () => { await h.getHook().iniciar(); });
    await act(async () => { emitRecordingStatus({ hasError: true, error: 'microfone interrompido', url: null }); });
    expect(h.getHook().gravando).toBe(false);
    expect(onErroParada).toHaveBeenCalledTimes(1);
    expect(onErroParada.mock.calls[0][0].message).toBe(m.composer_falha_gravacao());
    expect(recordDiagnostic).toHaveBeenCalledExactlyOnceWith({ evento: 'dictation.recording_failed', nivel: 'erro',
      codigo: 'recording_error', detalhe: 'microfone interrompido' }, undefined);
    expect(onFim).not.toHaveBeenCalled();
    expect(fakeRec.stop).toHaveBeenCalledTimes(1);
    expect(removeStatusListener).toHaveBeenCalledTimes(1);
    await h.unmount();
  });

  it('o arquivo que a gravação com erro deixou é entregue uma vez, depois de soltar o gravador; a que deu certo não o entrega', async () => {
    const onFim = vi.fn();
    const onLeftover = vi.fn(() => { expect(fakeRec.release).toHaveBeenCalled(); });
    const h = mountHook({ onFim, onLeftover });
    await h.mount({ onFim, onLeftover });
    await act(async () => { await h.getHook().iniciar(); });
    await act(async () => { emitRecordingStatus({ hasError: true, error: 'microfone interrompido', url: null }); });
    expect(onFim).not.toHaveBeenCalled();
    expect(onLeftover).toHaveBeenCalledExactlyOnceWith({ uri: 'file://fake.m4a', name: 'ditado.m4a', mime: 'audio/m4a' });
    await act(async () => { await h.getHook().iniciar(); });
    await act(async () => { await h.getHook().parar('botao'); });
    expect(onFim).toHaveBeenCalledTimes(1);
    expect(onLeftover).toHaveBeenCalledTimes(1);
    await h.unmount();
  });

  it('o reinício do áudio do iPhone troca o arquivo do gravador, e o que fica guardado é o da fala', async () => {
    const onLeftover = vi.fn();
    const h = mountHook({ onFim: vi.fn(), onLeftover });
    await h.mount({ onFim: vi.fn(), onLeftover });
    await act(async () => { await h.getHook().iniciar(); });
    const spoken = fakeRec.uri;
    try {
      fakeRec.uri = 'file://novo-e-vazio.m4a';
      await act(async () => { emitRecordingStatus({ mediaServicesDidReset: true, url: null }); });
      expect(onLeftover).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ uri: spoken }));
    } finally { fakeRec.uri = spoken; }
    await h.unmount();
  });

  it.each(['stop', 'status'] as const)('falha de forma finita quando %s não confirma a parada', async (missing) => {
    const stop = Promise.withResolvers<void>();
    fakeRec.stop = vi.fn(() => missing === 'stop' ? stop.promise : Promise.resolve());
    const onFim = vi.fn();
    const onErroParada = vi.fn();
    const h = mountHook({ onFim, onErroParada });
    await h.mount({ onFim, onErroParada });
    await act(async () => { await h.getHook().iniciar(); });
    let ending!: Promise<void>;
    await act(async () => { ending = h.getHook().parar('botao'); vi.advanceTimersByTime(4999); });
    expect(onFim).not.toHaveBeenCalled();
    expect(onErroParada).not.toHaveBeenCalled();
    expect(h.getHook().gravando).toBe(true);
    await act(async () => { vi.advanceTimersByTime(1); await ending; });
    expect(onFim).not.toHaveBeenCalled();
    expect(onErroParada).toHaveBeenCalledTimes(1);
    expect(onErroParada.mock.calls[0][0].cause).toBe('recording_status_timeout');
    expect(h.getHook().gravando).toBe(false);
    expect(removeStatusListener).toHaveBeenCalledTimes(1);
    expect(fakeRec.release).toHaveBeenCalledTimes(1);
    expect(vi.getTimerCount()).toBe(0);
    stop.resolve();
    await h.unmount();
  });

  it('erro nativo e rejeição de prepare propagam o erro somente uma vez', async () => {
    fakeRec.prepareToRecordAsync = vi.fn(async () => {
      emitRecordingStatus({ hasError: true, error: 'erro nativo de preparação', url: null });
      throw new Error('prepare rejeitou');
    });
    const onFim = vi.fn();
    const onErroParada = vi.fn();
    const h = mountHook({ onFim, onErroParada });
    await h.mount({ onFim, onErroParada });
    await act(async () => { await expect(h.getHook().iniciar()).resolves.toBeUndefined(); });
    expect(onErroParada).toHaveBeenCalledTimes(1);
    expect(onErroParada.mock.calls[0][0].message).toBe(m.composer_falha_gravacao());
    expect(recordDiagnostic).toHaveBeenCalledExactlyOnceWith({ evento: 'dictation.recording_failed', nivel: 'erro',
      codigo: 'recording_error', detalhe: 'erro nativo de preparação' }, undefined);
    expect(onFim).not.toHaveBeenCalled();
    expect(fakeRec.record).not.toHaveBeenCalled();
    expect(fakeRec.release).toHaveBeenCalledTimes(1);
    await h.unmount();
  });

  it('falha ao liberar no cleanup é informada sem rejeição pendente', async () => {
    const released = Promise.withResolvers<void>();
    const erro = new Error('release falhou');
    fakeRec.release = vi.fn(() => { throw erro; });
    const onFim = vi.fn();
    const onErroParada = vi.fn(() => { released.resolve(); });
    const h = mountHook({ onFim, onErroParada });
    await h.mount({ onFim, onErroParada });
    await act(async () => { await h.getHook().iniciar(); });
    await h.unmount();
    await act(async () => { await released.promise; });
    expect(onErroParada).toHaveBeenCalledTimes(1);
    expect(onErroParada).toHaveBeenCalledWith(erro);
    expect(removeStatusListener).toHaveBeenCalledTimes(1);
  });

  it('desmontar gravando (troca de conversa) para e entrega o áudio ao onFim de quem gravou', async () => {
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    await h.unmount();
    await act(async () => { await vi.runAllTimersAsync(); });
    expect(onFim).toHaveBeenCalledTimes(1);
    expect(onFim.mock.calls[0][1]).toBe('escondeu');
  });
});

describe('useDitado — medidor e segundo plano', () => {
  it('o limite é o da configuração relida antes de abrir a captação; o gravador nativo leva o máximo', async () => {
    const refresh = Promise.withResolvers<void>();
    const old = defaultStyleStore.getState();
    defaultStyleStore.setState({ ceilingMs: 60_000, refreshCeiling: () => refresh.promise });
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    try {
      await h.mount({ onFim });
      let starting!: Promise<void>;
      await act(async () => { starting = h.getHook().iniciar(); });
      expect(fakeRec.record).not.toHaveBeenCalled();
      await act(async () => {
        defaultStyleStore.setState({ ceilingMs: 15_000 });
        refresh.resolve();
        await starting;
      });
      expect(fakeRec.record).toHaveBeenCalledExactlyOnceWith({ forDuration: 1800 });
      expect(h.getHook().limit?.ceilingMs).toBe(15_000);
    } finally {
      refresh.resolve();
      await h.unmount();
      defaultStyleStore.setState({ ceilingMs: old.ceilingMs, refreshCeiling: old.refreshCeiling });
    }
  });

  it('Android antigo não tenta abrir o serviço que só existe no native-3', async () => {
    environment.runtime = 'native-2';
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    expect(setAudioMode).toHaveBeenCalledWith(expect.objectContaining({ allowsBackgroundRecording: false }));
    expect(requestNotificationPermissionsAsync).not.toHaveBeenCalled();
    await act(async () => { changeAppState('background'); });
    expect(onFim.mock.calls[0]?.[1]).toBe('escondeu');
    await h.unmount();
  });

  it('iOS já tem áudio em segundo plano e não pede notificações', async () => {
    environment.os = 'ios';
    environment.runtime = 'native-2';
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    expect(setAudioMode).toHaveBeenCalledWith(expect.objectContaining({ allowsBackgroundRecording: true }));
    expect(requestNotificationPermissionsAsync).not.toHaveBeenCalled();
    await act(async () => { changeAppState('background'); });
    expect(fakeRec.stop).not.toHaveBeenCalled();
    await act(async () => { changeAppState('active'); await h.getHook().parar('botao'); });
    await h.unmount();
  });

  it('notificação negada no Android grava só com o app na frente', async () => {
    vi.mocked(requestNotificationPermissionsAsync).mockResolvedValueOnce({ granted: false } as never);
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    expect(setAudioMode).toHaveBeenCalledWith(expect.objectContaining({ allowsBackgroundRecording: false }));
    expect(h.getHook().gravando).toBe(true);
    await act(async () => { changeAppState('background'); });
    expect(fakeRec.stop).toHaveBeenCalledTimes(1);
    expect(onFim.mock.calls[0]?.[1]).toBe('escondeu');
    expect(recordDiagnostic).toHaveBeenCalledWith({ evento: 'dictation.background_unavailable', nivel: 'aviso',
      codigo: 'notifications_denied' }, undefined);
    expect(toastAviso).toHaveBeenCalledExactlyOnceWith(m.composer_ditado_so_na_frente());
    // Segunda gravação ainda sem permissão: o aviso não se repete.
    vi.mocked(requestNotificationPermissionsAsync).mockResolvedValueOnce({ granted: false } as never);
    await act(async () => { changeAppState('active'); await h.getHook().iniciar(); });
    await act(async () => { await h.getHook().parar('botao'); });
    expect(toastAviso).toHaveBeenCalledOnce();
    await h.unmount();
  });

  it('servidor lento não segura o início: grava com o teto anterior e registra', async () => {
    const old = defaultStyleStore.getState();
    defaultStyleStore.setState({ ceilingMs: 60_000, refreshCeiling: () => new Promise<void>(() => {}) });
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    try {
      await h.mount({ onFim });
      let starting!: Promise<void>;
      await act(async () => { starting = h.getHook().iniciar(); });
      expect(fakeRec.record).not.toHaveBeenCalled();
      await act(async () => { vi.advanceTimersByTime(1_000); await starting; });
      expect(fakeRec.record).toHaveBeenCalledExactlyOnceWith({ forDuration: 1800 });
      expect(h.getHook().limit?.ceilingMs).toBe(60_000);
      expect(h.getHook().gravando).toBe(true);
      expect(recordDiagnostic).toHaveBeenCalledWith({ evento: 'dictation.ceiling_stale', nivel: 'aviso',
        codigo: 'ceiling_refresh_timeout' }, undefined);
      await act(async () => { await h.getHook().parar('botao'); });
    } finally {
      await h.unmount();
      defaultStyleStore.setState({ ceilingMs: old.ceilingMs, refreshCeiling: old.refreshCeiling });
    }
  });

  it('sem timers JS em segundo plano, o gravador nativo encerra nos 30 minutos', async () => {
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    const old = defaultStyleStore.getState();
    defaultStyleStore.setState({ ceilingMs: 180_000, refreshCeiling: async () => {} });
    try {
      await h.mount({ onFim });
      await act(async () => { await h.getHook().iniciar(); });
      expect(fakeRec.record).toHaveBeenCalledWith({ forDuration: 1800 });
      await act(async () => { changeAppState('background'); });
      // Timers JS suspensos: só o relógio de parede anda.
      vi.setSystemTime(Date.now() + 1_799_700);
      await act(async () => { emitRecordingStatus(); });
      expect(h.getHook().gravando).toBe(false);
      expect(onFim).toHaveBeenCalledTimes(1);
      expect(onFim.mock.calls[0]?.[1]).toBe('teto');
      await h.unmount();
    } finally {
      defaultStyleStore.setState({ ceilingMs: old.ceilingMs, refreshCeiling: old.refreshCeiling });
    }
  });

  it('app suspenso que volta depois do limite para na hora, com o áudio inteiro', async () => {
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    await act(async () => { changeAppState('background'); });
    vi.setSystemTime(Date.now() + 420_000);
    expect(onFim).not.toHaveBeenCalled();
    await act(async () => { changeAppState('active'); });
    expect(onFim).toHaveBeenCalledTimes(1);
    expect(onFim.mock.calls[0]?.[1]).toBe('teto');
    expect(onFim.mock.calls[0]?.[3]).toMatchObject({ durationMs: 420_000 });
    await h.unmount();
  });

  it('microfone cortado antes do limite não conta como limite, mesmo voltando depois dele', async () => {
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    await act(async () => { changeAppState('background'); });
    // A ligação pausa o gravador aos 2 minutos; o relógio de parede segue.
    fakeRec.getStatus.mockReturnValue({ isRecording: false, durationMillis: 120_000 });
    vi.setSystemTime(Date.now() + 600_000);
    await act(async () => { changeAppState('active'); });
    expect(onFim).toHaveBeenCalledTimes(1);
    expect(onFim.mock.calls[0]?.[1]).toBe('escondeu');
    expect(onFim.mock.calls[0]?.[3]).toMatchObject({ durationMs: 120_000 });
    await h.unmount();
  });

  it('fim nativo bem antes do teto é interrupção e não teto', async () => {
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    const old = defaultStyleStore.getState();
    defaultStyleStore.setState({ ceilingMs: 180_000, refreshCeiling: async () => {} });
    try {
      await h.mount({ onFim });
      await act(async () => { await h.getHook().iniciar(); });
      await act(async () => { changeAppState('background'); });
      vi.setSystemTime(Date.now() + 10_000);
      await act(async () => { emitRecordingStatus(); });
      expect(onFim).toHaveBeenCalledTimes(1);
      expect(onFim.mock.calls[0]?.[1]).toBe('escondeu');
      await h.unmount();
    } finally {
      defaultStyleStore.setState({ ceilingMs: old.ceilingMs, refreshCeiling: old.refreshCeiling });
    }
  });

  it('publica amostras sem redesenhar o Composer a cada nível', async () => {
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    const renders = h.renderCount();
    for (const metering of [-20, -18, -25]) {
      fakeRec.getStatus.mockReturnValue({ metering });
      await act(async () => { vi.advanceTimersByTime(55); });
    }
    expect(h.renderCount()).toBe(renders);
    expect(h.getHook().rms.value).toBeCloseTo(0.28117);
    await act(async () => { await h.getHook().parar('botao'); });
    await h.unmount();
  });

  it('continua gravando ao abrir Fotos e finaliza por botão ao voltar', async () => {
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    await act(async () => { changeAppState('inactive'); changeAppState('background'); });
    expect(fakeRec.stop).not.toHaveBeenCalled();
    expect(h.getHook().gravando).toBe(true);
    fakeRec.getStatus.mockReturnValue({ isRecording: true, metering: -20 });
    await act(async () => { changeAppState('active'); await h.getHook().parar('botao'); });
    expect(onFim.mock.calls[0]?.[1]).toBe('botao');
    await h.unmount();
  });

  it('ao voltar com captação pausada conserva o áudio e fecha a gravação', async () => {
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    await act(async () => { changeAppState('background'); });
    fakeRec.getStatus.mockReturnValue({ isRecording: false, metering: -20 });
    await act(async () => { changeAppState('active'); });
    expect(h.getHook().gravando).toBe(false);
    expect(onFim).toHaveBeenCalledTimes(1);
    expect(onFim.mock.calls[0]?.[1]).toBe('escondeu');
    await h.unmount();
  });
});

describe('useDitado — VAD e teto', () => {
  it('sem mãos-livres o silêncio depois da fala não encerra a gravação', async () => {
    fakeRec.getStatus.mockReturnValue({ metering: -20 });
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => {
      await h.getHook().iniciar();
      vi.advanceTimersByTime(600);
    });
    fakeRec.getStatus.mockReturnValue({ metering: -160 });
    await act(async () => { vi.advanceTimersByTime(10_000); });
    expect(h.getHook().gravando).toBe(true);
    expect(fakeRec.stop).not.toHaveBeenCalled();
    expect(onFim).not.toHaveBeenCalled();
    await act(async () => { await h.getHook().parar('botao'); });
    expect(onFim.mock.calls[0]?.[1]).toBe('botao');
    await h.unmount();
  });

  it('com mãos-livres encerra por silêncio depois de ouvir fala usando o RMS bruto', async () => {
    fakeRec.getStatus.mockReturnValue({ metering: -20 });
    const onFim = vi.fn();
    const h = mountHook({ onFim, handsFree: true });
    await h.mount({ onFim, handsFree: true });
    await act(async () => {
      await h.getHook().iniciar();
      vi.advanceTimersByTime(600);
    });
    expect(h.getHook().rms.value).toBeCloseTo(0.5);
    fakeRec.getStatus.mockReturnValue({ metering: -160 });
    await act(async () => { vi.advanceTimersByTime(2300); });
    expect(onFim.mock.calls[0]?.[1]).toBe('silencio');
    expect(fakeRec.stop).toHaveBeenCalledTimes(1);
    await h.unmount();
  });

  it('com mãos-livres, fora da tela a fala que termina encerra pelo VAD como escondeu', async () => {
    const onFim = vi.fn();
    const h = mountHook({ onFim, handsFree: true });
    await h.mount({ onFim, handsFree: true });
    await act(async () => { await h.getHook().iniciar(); });
    await act(async () => { changeAppState('background'); });
    fakeRec.getStatus.mockReturnValue({ metering: -20 });
    await act(async () => { vi.advanceTimersByTime(600); });
    expect(fakeRec.stop).not.toHaveBeenCalled();
    fakeRec.getStatus.mockReturnValue({ metering: -160 });
    await act(async () => { vi.advanceTimersByTime(2300); });
    expect(fakeRec.stop).toHaveBeenCalledTimes(1);
    expect(onFim.mock.calls[0]?.[1]).toBe('escondeu');
    await h.unmount();
  });

  it('sem metering não usa VAD e encerra pelo teto lido da configuração', async () => {
    // A releitura da config no começo da gravação traria outro teto; aqui o teto é o da store.
    const refreshCeiling = defaultStyleStore.getState().refreshCeiling;
    defaultStyleStore.setState({ ceilingMs: 180_000, refreshCeiling: async () => {} });
    fakeRec.getStatus.mockReturnValue({});
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => {
      await h.getHook().iniciar();
      vi.advanceTimersByTime(5000);
    });
    expect(h.getHook().rms.value).toBe(0);
    expect(fakeRec.stop).not.toHaveBeenCalled();
    await act(async () => { vi.advanceTimersByTime(175_100); });
    expect(onFim.mock.calls[0]?.[1]).toBe('teto');
    expect(fakeRec.stop).toHaveBeenCalledTimes(1);
    await h.unmount();
    defaultStyleStore.setState({ refreshCeiling });
    defaultStyleStore.getState()._zerarParaTeste();
  });
});

describe('useDitado — limite escolhido durante a gravação', () => {
  // Sem servidor escolhido e sem configuração lida, o limite é o padrão de 5 minutos.
  async function recording() {
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    const change = (minutes: number) => act(async () => h.getHook().limit!.change(minutes));
    const advance = (ms: number) => act(async () => { vi.advanceTimersByTime(ms); });
    return { h, onFim, change, advance };
  }
  beforeEach(() => {
    defaultStyleStore.getState()._zerarParaTeste();
    patchConfig.mockReset().mockResolvedValue({ campos: {} });
    toastErro.mockClear();
    vibrate.mockClear();
  });
  afterEach(() => defaultStyleStore.getState()._zerarParaTeste());

  it('vale já para a gravação em curso, fica salvo e a encerra no tempo novo', async () => {
    const { h, onFim, change, advance } = await recording();
    await advance(60_000);
    await change(10);
    expect(patchConfig).toHaveBeenCalledExactlyOnceWith({ dictation_max_minutes: 10 });
    expect(h.getHook().limit?.ceilingMs).toBe(600_000);
    await advance(270_000);
    expect(fakeRec.stop).not.toHaveBeenCalled();
    await advance(270_100);
    expect(onFim).toHaveBeenCalledTimes(1);
    expect(onFim.mock.calls[0]?.[1]).toBe('teto');
    expect(onFim.mock.calls[0]?.[3].durationMs).toBeGreaterThanOrEqual(600_000);
    expect(h.getHook().limit).toBeNull();
    await h.unmount();
  });

  it('não salvou: volta ao limite anterior e avisa', async () => {
    patchConfig.mockRejectedValue(new Error('502'));
    const { h, change } = await recording();
    await change(20);
    expect(h.getHook().limit?.ceilingMs).toBe(300_000);
    expect(toastErro).toHaveBeenCalledExactlyOnceWith(m.dictation_limit_save_failed({ n: 5, error: '502' }));
    await act(async () => { await h.getHook().parar('botao'); });
    await h.unmount();
  });

  it('a falha que chega depois do limite antigo não corta a fala no meio', async () => {
    const save = Promise.withResolvers<never>();
    patchConfig.mockReturnValue(save.promise);
    const { h, change, advance } = await recording();
    await change(10);
    await advance(330_000);
    await act(async () => { save.reject(new Error('502')); });
    expect(toastErro).toHaveBeenCalledTimes(1);
    expect(fakeRec.stop).not.toHaveBeenCalled();
    expect(h.getHook().limit?.ceilingMs).toBe(600_000);
    await act(async () => { await h.getHook().parar('botao'); });
    await h.unmount();
  });

  it('recusa um tempo que a gravação já passou', async () => {
    const { h, change, advance } = await recording();
    await change(10);
    await advance(330_000);
    await change(5);
    expect(patchConfig).toHaveBeenCalledTimes(1);
    expect(h.getHook().limit?.ceilingMs).toBe(600_000);
    await act(async () => { await h.getHook().parar('botao'); });
    await h.unmount();
  });

  it('o último minuto avisa e vibra uma vez; mais tempo tira o aviso', async () => {
    const { h, change, advance } = await recording();
    await advance(238_000);
    expect(h.getHook().limit?.lastMinute).toBe(false);
    expect(vibrate).not.toHaveBeenCalled();
    await advance(3_000);
    expect(h.getHook().limit?.lastMinute).toBe(true);
    await advance(10_000);
    expect(vibrate).toHaveBeenCalledExactlyOnceWith('warning');
    await change(10);
    expect(h.getHook().limit?.lastMinute).toBe(false);
    await act(async () => { await h.getHook().parar('botao'); });
    await h.unmount();
  });
});

describe('useDitado — iPhone em WAV e pedaços durante a fala', () => {
  const server: Server = { id: 'srv-pieces', label: 'A', baseUrl: 'https://a.test', token: 't' };
  /** Fala (-24 dB) com pausas (-54 dB) nos intervalos dados, em ms desde o início da gravação. */
  function speech(startedAt: { ms: number }, pauses: [number, number][]) {
    fakeRec.getStatus = vi.fn(() => {
      const ms = Date.now() - startedAt.ms;
      wavFile.writtenMs = ms;
      const quiet = pauses.some(([a, b]) => ms > a && ms <= b);
      return { isRecording: true, durationMillis: ms, metering: quiet ? -54 : (Math.floor(ms / 55) % 2 ? -28 : -24) };
    });
  }
  async function startIos(opts: { server?: Server | null; pieces?: boolean } = { server, pieces: true }) {
    const onFim = vi.fn();
    const h = mountHook({ onFim, ...opts });
    await h.mount({ onFim, ...opts });
    const startedAt = { ms: 0 };
    await act(async () => { await h.getHook().iniciar(); });
    startedAt.ms = Date.now();
    return { h, onFim, startedAt };
  }

  beforeEach(() => {
    environment.os = 'ios';
    wavFile.writtenMs = 0;
    wavFile.opened = 0;
    wavFile.closed = 0;
    fakeRec.uri = 'file://ditado.wav';
    transcribePiece.mockReset().mockResolvedValue({ raw: 'pedaço', provider: 'Groq', aviso: null });
    dictationStyleStore(server).setState({ refreshCeiling: async () => {} });
  });

  it('diz onde grava o WAV ao começar; o .m4a, que cortado não abre, não', async () => {
    const props = { onFim: vi.fn(), onStart: vi.fn(), server, pieces: true };
    for (const os of ['ios', 'android']) {
      environment.os = os;
      const h = mountHook(props);
      await h.mount(props);
      await act(async () => { await h.getHook().iniciar(); });
      await act(async () => { await h.getHook().parar('botao'); });
      await h.unmount();
    }
    expect(props.onFim).toHaveBeenCalledTimes(2);
    expect(props.onStart).toHaveBeenCalledExactlyOnceWith({ uri: 'file://ditado.wav', name: 'ditado.wav', mime: 'audio/wav' });
  });

  it('grava WAV PCM16 16 kHz mono com medidor e entrega ditado.wav', async () => {
    const { h, onFim } = await startIos();
    expect(createRecorder).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
      extension: '.wav', outputFormat: 'lpcm', sampleRate: 16000, numberOfChannels: 1, linearPCMBitDepth: 16,
      linearPCMIsBigEndian: false, linearPCMIsFloat: false, isMeteringEnabled: true,
    }));
    await act(async () => { await h.getHook().parar('botao'); });
    const file = onFim.mock.calls[0][0] as File;
    expect([file.name, file.type]).toEqual(['ditado.wav', 'audio/wav']);
    await h.unmount();
  });

  it('gravador WAV que não prepara cai no .m4a de hoje, sem pedaços', async () => {
    fakeRec.prepareToRecordAsync.mockRejectedValueOnce(new Error('formato recusado'));
    const { h, onFim, startedAt } = await startIos();
    expect(createRecorder).toHaveBeenCalledTimes(2);
    expect(createRecorder).toHaveBeenLastCalledWith(expect.objectContaining({ extension: '.m4a' }));
    expect(fakeRec.release).toHaveBeenCalledTimes(1);
    speech(startedAt, [[9000, 9600]]);
    await act(async () => { vi.advanceTimersByTime(16_000); });
    await act(async () => { await h.getHook().parar('botao'); });
    expect(transcribePiece).not.toHaveBeenCalled();
    const [file, , , , pieces] = onFim.mock.calls[0];
    expect((file as File).name).toBe('ditado.m4a');
    expect(pieces ?? null).toBeNull();
    await h.unmount();
  });

  it('ditado de 6 s, sem corte: vai inteiro como um pedaço só, ao parar', async () => {
    const { h, onFim, startedAt } = await startIos();
    speech(startedAt, [[3000, 3150]]);
    await act(async () => { vi.advanceTimersByTime(6_000); });
    expect(transcribePiece).not.toHaveBeenCalled();
    await act(async () => { await h.getHook().parar('botao'); });
    expect(transcribePiece).toHaveBeenCalledTimes(1);
    await expect((onFim.mock.calls[0][4] as PiecesHandle).result).resolves.toMatchObject({ raw: 'pedaço', count: 1 });
    await h.unmount();
  });

  it('16 s com uma pausa: um pedaço sai durante a fala e o resto ao parar', async () => {
    const { h, onFim, startedAt } = await startIos();
    speech(startedAt, [[9000, 9600]]);
    await act(async () => { vi.advanceTimersByTime(10_000); });
    expect(transcribePiece).toHaveBeenCalledTimes(1);
    expect(transcribePiece.mock.calls[0][0]).toEqual(server);
    await act(async () => { vi.advanceTimersByTime(6_000); });
    await act(async () => { await h.getHook().parar('botao'); });
    expect(transcribePiece).toHaveBeenCalledTimes(2);
    const pieces = onFim.mock.calls[0][4] as PiecesHandle;
    await expect(pieces.result).resolves.toMatchObject({ raw: 'pedaço pedaço' });
    expect(wavFile.closed).toBe(wavFile.opened);
    await h.unmount();
  });

  it('app em segundo plano no meio da gravação desiste dos pedaços e aborta o que está em voo', async () => {
    transcribePiece.mockImplementation(() => new Promise(() => {}));
    const { h, onFim, startedAt } = await startIos();
    speech(startedAt, [[9000, 9600]]);
    await act(async () => { vi.advanceTimersByTime(10_000); });
    const signal = transcribePiece.mock.calls[0][2] as AbortSignal;
    await act(async () => { changeAppState('background'); });
    expect(signal.aborted).toBe(true);
    await act(async () => { changeAppState('active'); vi.advanceTimersByTime(6_000); });
    await act(async () => { await h.getHook().parar('botao'); });
    expect(transcribePiece).toHaveBeenCalledTimes(1);
    expect(onFim.mock.calls[0][4] ?? null).toBeNull();
    expect(recordDiagnostic).toHaveBeenCalledWith(expect.objectContaining({ evento: 'dictation.pieces_fallback', codigo: 'background' }), undefined);
    await h.unmount();
  });

  it.each([
    ['servidor de convite', { server: { ...server, invite: true }, pieces: true }],
    ['quem não pediu pedaços (ditado sem conversa)', { server, pieces: false }],
  ])('%s: grava no .m4a de hoje e não manda pedaços', async (_case, opts) => {
    const { h, onFim, startedAt } = await startIos(opts);
    expect(createRecorder).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ extension: '.m4a' }));
    speech(startedAt, [[9000, 9600]]);
    await act(async () => { vi.advanceTimersByTime(16_000); });
    await act(async () => { await h.getHook().parar('botao'); });
    expect(transcribePiece).not.toHaveBeenCalled();
    expect(onFim.mock.calls[0][4] ?? null).toBeNull();
    expect((onFim.mock.calls[0][0] as File).name).toBe('ditado.m4a');
    await h.unmount();
  });

  it('Android continua no .m4a de hoje e sem pedaços', async () => {
    environment.os = 'android';
    const { h, onFim, startedAt } = await startIos();
    expect(createRecorder).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ extension: '.m4a' }));
    speech(startedAt, [[9000, 9600]]);
    await act(async () => { vi.advanceTimersByTime(16_000); });
    await act(async () => { await h.getHook().parar('botao'); });
    expect(transcribePiece).not.toHaveBeenCalled();
    expect(onFim.mock.calls[0][4] ?? null).toBeNull();
    expect((onFim.mock.calls[0][0] as File).name).toBe('ditado.m4a');
    await h.unmount();
  });
});

describe('useDitado — sessão de áudio do iPhone', () => {
  it('um tocador mudo segura a sessão enquanto grava, para outro tocador que pausa não parar o gravador', async () => {
    environment.os = 'ios';
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    expect(sessionHold.created).toHaveLength(1);
    const [{ source, options, player }] = sessionHold.created;
    // "UklGR" é o "RIFF" do cabeçalho WAV em base64.
    expect(String(source)).toMatch(/^data:audio\/wav;base64,UklGR/);
    expect(options).toEqual({ keepAudioSessionActive: true });
    expect(player).toMatchObject({ loop: true, volume: 0 });
    expect(player.play).toHaveBeenCalledTimes(1);
    expect(player.release).not.toHaveBeenCalled();
    await act(async () => { await h.getHook().parar('botao'); });
    expect(player.release).toHaveBeenCalledTimes(1);
    await h.unmount();
  });

  it('tocador mudo que não começa a tocar não segura o microfone além do prazo e fica no diário', async () => {
    environment.os = 'ios';
    sessionHold.startsPlaying = false;
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    let started = false;
    await act(async () => { void h.getHook().iniciar().then(() => { started = true; }); });
    expect(fakeRec.record).not.toHaveBeenCalled();
    await act(async () => { await vi.advanceTimersByTimeAsync(1_000); });
    expect(started).toBe(true);
    expect(fakeRec.record).toHaveBeenCalledTimes(1);
    expect(recordDiagnostic).toHaveBeenCalledWith({ evento: 'dictation.recording_failed', nivel: 'aviso',
      codigo: 'session_hold_not_playing' }, undefined);
    await act(async () => { await h.getHook().parar('botao'); });
    await h.unmount();
  });

  it('fora do iPhone não toca nada durante a gravação', async () => {
    const onFim = vi.fn();
    const h = mountHook({ onFim });
    await h.mount({ onFim });
    await act(async () => { await h.getHook().iniciar(); });
    await act(async () => { await h.getHook().parar('botao'); });
    expect(sessionHold.created).toHaveLength(0);
    await h.unmount();
  });
});
