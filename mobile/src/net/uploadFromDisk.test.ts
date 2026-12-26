import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const native = vi.hoisted(() => ({
  upload: vi.fn(),
  uris: [] as string[],
  exists: true,
}));
const device = vi.hoisted(() => ({ OS: 'android', state: 'active' }));

vi.mock('react-native', () => ({
  Platform: { get OS() { return device.OS; } },
  AppState: { get currentState() { return device.state; } },
}));

vi.mock('expo-file-system', () => ({
  File: class {
    name = 'pacote.zip';
    constructor(uri: string) { native.uris.push(uri); }
    get exists() { return native.exists; }
    upload(url: string, options: unknown) { return native.upload(url, options); }
  },
}));

import * as m from '@hangar/core/src/paraglide/messages';
import { sendFromDisk } from './uploadFromDisk';

const URL_UPLOAD = 'http://maquina:8765/api/sessions/s/upload';

describe('sendFromDisk', () => {
  beforeEach(() => {
    native.upload.mockReset();
    native.uris = [];
    native.exists = true;
    device.OS = 'android';
    device.state = 'active';
  });
  afterEach(() => { vi.useRealTimers(); });

  it('sobe o arquivo do disco com os cabeçalhos do pedido e devolve a resposta do servidor', async () => {
    native.upload.mockResolvedValue({ status: 200, body: '{"path":"/up/pacote.zip"}', headers: { 'content-type': 'application/json' } });
    const headers = { 'Content-Type': 'application/zip', 'X-Filename': 'pacote.zip', Authorization: 'Bearer t' };
    const signal = new AbortController().signal;
    const res = await sendFromDisk('file:///docs/pacote.zip')(URL_UPLOAD, { method: 'POST', headers, signal });
    expect(native.uris).toEqual(['file:///docs/pacote.zip']);
    expect(native.upload).toHaveBeenCalledExactlyOnceWith(URL_UPLOAD, { httpMethod: 'POST', headers, sessionType: 'background', signal });
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ path: '/up/pacote.zip' });
  });

  it('erro HTTP do servidor chega como resposta, não como queda de rede', async () => {
    native.upload.mockResolvedValue({ status: 413, body: '{"detail":"grande demais"}', headers: {} });
    const res = await sendFromDisk('file:///docs/pacote.zip')(URL_UPLOAD, { method: 'POST', headers: {} });
    expect(res.ok).toBe(false);
    expect(res.status).toBe(413);
  });

  it('prazo estourado rejeita com o motivo do sinal, não com o AbortError do envio nativo', async () => {
    const controller = new AbortController();
    const reason = new DOMException('prazo', 'TimeoutError');
    native.upload.mockImplementation(async () => {
      controller.abort(reason);
      throw new DOMException('Aborted', 'AbortError');
    });
    const reply = sendFromDisk('file:///docs/pacote.zip')(URL_UPLOAD, { method: 'POST', headers: {}, signal: controller.signal });
    await expect(reply).rejects.toBe(reason);
  });

  it('prazo que estoura antes do envio começar rejeita com o motivo do sinal', async () => {
    const controller = new AbortController();
    const reason = new DOMException('prazo', 'TimeoutError');
    native.upload.mockImplementation(async (_url: string, options: { signal?: AbortSignal }) => {
      if (options.signal?.aborted) throw new DOMException('Aborted', 'AbortError');
      return { status: 200, body: '{}', headers: {} };
    });
    const reply = sendFromDisk('file:///docs/pacote.zip')(URL_UPLOAD, { method: 'POST', headers: {}, signal: controller.signal });
    controller.abort(reason);
    await expect(reply).rejects.toBe(reason);
  });

  it('queda da rede no envio nativo vira a frase do app e guarda a causa', async () => {
    const failure = new Error('UnableToUploadException: Unable to upload a file: A conexão de rede foi perdida. (at ExpoFileSystem/FileSystemUploadTask.swift:286)');
    native.upload.mockRejectedValue(failure);
    await expect(sendFromDisk('file:///docs/pacote.zip')(URL_UPLOAD, { method: 'POST', headers: {} }))
      .rejects.toMatchObject({ message: m.attachment_upload_interrupted(), cause: failure });
  });

  it('arquivo que sumiu do aparelho não é dado como queda da rede', async () => {
    const failure = new Error('Unable to upload a file: File does not exist');
    native.upload.mockRejectedValue(failure);
    await expect(sendFromDisk('file:///docs/pacote.zip')(URL_UPLOAD, { method: 'POST', headers: {} })).rejects.toBe(failure);
  });

  // Como o envio nativo: só termina quando o sinal cancela.
  const untilAborted = (_url: string, options: { signal: AbortSignal }) => new Promise((_resolve, reject) => {
    options.signal.addEventListener('abort', () => reject(new DOMException('Aborted', 'AbortError')), { once: true });
  });

  it('no iOS, arquivo que sumiu falha antes do envio nativo, que fecharia o app', async () => {
    device.OS = 'ios';
    native.exists = false;
    await expect(sendFromDisk('file:///docs/pacote.zip')(URL_UPLOAD, { method: 'POST', headers: {} }))
      .rejects.toThrow(m.native_attach_read_failed({ name: 'pacote.zip' }));
    expect(native.upload).not.toHaveBeenCalled();
  });

  it('no iOS, o envio parado só desiste com o app na frente, e o progresso recomeça a conta', async () => {
    vi.useFakeTimers();
    device.OS = 'ios';
    device.state = 'background';
    native.upload.mockImplementation(untilAborted);
    const failed = vi.fn();
    const reply = sendFromDisk('file:///docs/pacote.zip')(URL_UPLOAD, { method: 'POST', headers: {} }).catch(failed);
    await vi.waitFor(() => expect(native.upload).toHaveBeenCalled());
    await vi.advanceTimersByTimeAsync(10 * 60_000);
    expect(failed).not.toHaveBeenCalled();
    device.state = 'active';
    await vi.advanceTimersByTimeAsync(20_000);
    native.upload.mock.calls[0][1].onProgress();
    await vi.advanceTimersByTimeAsync(20_000);
    expect(failed).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(20_000);
    await reply;
    expect(failed).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ message: m.attachment_upload_interrupted() }));
  });

  it('no iOS, o prazo corrido não derruba o envio, e o cancelamento de quem chamou sim', async () => {
    vi.useFakeTimers();
    device.OS = 'ios';
    native.upload.mockImplementation(untilAborted);
    const send = (signal: AbortSignal) => sendFromDisk('file:///docs/pacote.zip')(URL_UPLOAD, { method: 'POST', headers: {}, signal });
    const late = new AbortController();
    const first = send(late.signal);
    first.catch(() => {});
    await vi.waitFor(() => expect(native.upload).toHaveBeenCalledTimes(1));
    late.abort(new DOMException('prazo', 'TimeoutError'));
    expect(native.upload.mock.calls[0][1].signal.aborted).toBe(false);

    const removed = new AbortController();
    const reason = new DOMException('removido', 'AbortError');
    const second = send(removed.signal);
    await vi.waitFor(() => expect(native.upload).toHaveBeenCalledTimes(2));
    removed.abort(reason);
    await expect(second).rejects.toBe(reason);
  });
});
