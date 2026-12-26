import { beforeEach, describe, expect, it, vi } from 'vitest';

const native = vi.hoisted(() => ({
  upload: vi.fn(),
  uris: [] as string[],
}));

vi.mock('expo-file-system', () => ({
  File: class {
    constructor(uri: string) { native.uris.push(uri); }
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
  });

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
      .rejects.toMatchObject({ message: m.attachment_upload_connection_lost(), cause: failure });
  });

  it('arquivo que sumiu do aparelho não é dado como queda da rede', async () => {
    const failure = new Error('Unable to upload a file: File does not exist');
    native.upload.mockRejectedValue(failure);
    await expect(sendFromDisk('file:///docs/pacote.zip')(URL_UPLOAD, { method: 'POST', headers: {} })).rejects.toBe(failure);
  });
});
