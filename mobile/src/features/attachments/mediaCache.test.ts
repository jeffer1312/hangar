import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// Sistema de arquivos em memória: só o tamanho e a data de cada caminho, que é o que o cache lê.
type Job = (task: FakeTask) => Promise<string | null>;
interface FakeTask {
  url: string; dest: string; opts: { headers?: Record<string, string>; onProgress?: (p: { bytesWritten: number; totalBytes: number }) => void; signal?: AbortSignal };
  state: string; resumeData?: string; released: boolean;
}
const fs = vi.hoisted(() => ({
  files: new Map<string, { size: number; mtime: number; text?: string }>(),
  dirs: new Set<string>(),
  jobs: [] as Job[],
  tasks: [] as FakeTask[],
  restored: [] as { state: Record<string, unknown>; opts: unknown }[],
  store: new Map<string, string>(),
  shared: [] as { url: string; options: Record<string, string> }[],
  intent: vi.fn(),
  clearVideo: vi.fn(async () => {}),
  platform: { OS: 'android' as 'android' | 'ios' },
  diag: vi.fn(),
  // Falhas de arrumação: a varredura do índice e a remoção do pedaço do download.
  failIndexScan: false,
  failPartDelete: false,
}));

vi.mock('expo-file-system', () => {
  const path = (parts: unknown[]) => parts.map((p) => (typeof p === 'string' ? p : (p as { uri: string }).uri)).join('/');
  class Directory {
    uri: string;
    constructor(...parts: unknown[]) { this.uri = path(parts); }
    get name() { return this.uri.split('/').pop()!; }
    create() { fs.dirs.add(this.uri); }
    get exists() { return fs.dirs.has(this.uri) || [...fs.files.keys()].some((k) => k.startsWith(`${this.uri}/`)); }
    get size() { return [...fs.files].filter(([k]) => k.startsWith(`${this.uri}/`)).reduce((n, [, f]) => n + f.size, 0); }
    list() { return [...fs.files.keys()].filter((k) => k.startsWith(`${this.uri}/`) && !k.slice(this.uri.length + 1).includes('/')).map((k) => new File(k)); }
    delete() { for (const k of [...fs.files.keys()]) if (k.startsWith(`${this.uri}/`)) fs.files.delete(k); fs.dirs.delete(this.uri); }
  }
  class File {
    uri: string;
    constructor(...parts: unknown[]) { this.uri = path(parts); }
    get name() { return this.uri.split('/').pop()!; }
    get exists() { return fs.files.has(this.uri); }
    get size() { return fs.files.get(this.uri)?.size ?? 0; }
    get modificationTime() { return fs.files.get(this.uri)?.mtime ?? null; }
    get contentUri() { return `content://${this.uri}`; }
    delete() {
      if (fs.failPartDelete && this.uri.endsWith('.hangar-part')) throw new Error('EBUSY');
      fs.files.delete(this.uri);
    }
    write(text: string) { fs.files.set(this.uri, { size: text.length, mtime: Date.now(), text }); }
    textSync() { return fs.files.get(this.uri)?.text ?? ''; }
    moveSync(dest: File) { fs.files.set(dest.uri, fs.files.get(this.uri)!); fs.files.delete(this.uri); this.uri = dest.uri; }
    copySync(dest: File) { fs.files.set(dest.uri, { ...fs.files.get(this.uri)! }); }
    static createDownloadTask(url: string, dest: File, opts: FakeTask['opts']) { return makeTask(url, dest.uri, opts); }
  }
  function makeTask(url: string, dest: string, opts: FakeTask['opts'], resumeData?: string) {
    const t: FakeTask = { url, dest, opts, state: resumeData ? 'paused' : 'idle', resumeData, released: false };
    fs.tasks.push(t);
    const run = async () => {
      t.state = 'active';
      const job = fs.jobs.shift();
      if (!job) throw new Error('no job queued');
      try {
        const r = await job(t);
        t.state = r ? 'completed' : 'paused';
        return r ? new File(r) : null;
      } catch (e) {
        t.state = 'error';
        throw e;
      }
    };
    return Object.assign(t, { downloadAsync: run, resumeAsync: run, release: () => { t.released = true; } });
  }
  const DownloadTask = {
    fromSavable(state: { url: string; fileUri: string; resumeData: string }, opts: unknown) {
      fs.restored.push({ state, opts });
      return makeTask(state.url, state.fileUri, { ...(opts as object), headers: (state as { headers?: Record<string, string> }).headers }, state.resumeData);
    },
  };
  return { Directory, File, DownloadTask, Paths: { cache: new Directory('cache') } };
});
vi.mock('react-native-mmkv', () => ({
  createMMKV: () => ({
    getString: (k: string) => fs.store.get(k),
    set: (k: string, v: string) => { fs.store.set(k, v); },
    remove: (k: string) => fs.store.delete(k),
    getAllKeys: () => {
      if (fs.failIndexScan) throw new Error('index unreadable');
      return [...fs.store.keys()];
    },
    clearAll: () => fs.store.clear(),
  }),
}));
vi.mock('react-native', () => ({ Platform: fs.platform }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), registrarDiag: fs.diag }));
vi.mock('expo-intent-launcher', () => ({ startActivityAsync: fs.intent }));
vi.mock('expo-sharing', () => ({ shareAsync: async (url: string, options: Record<string, string>) => { fs.shared.push({ url, options }); } }));
vi.mock('expo-video', () => ({ clearVideoCacheAsync: fs.clearVideo, getCurrentVideoCacheSize: () => 7 }));
vi.mock('@hangar/core/src/paraglide/messages', async (importOriginal) => ({ ...await importOriginal<object>(), file_card_failed: () => 'failed',
  native_pdf_download_failed: ({ reason }: { reason: string }) => reason,
  native_pdf_reader_failed: ({ reason }: { reason: string }) => reason,
  arq_pdf_sem_leitor: () => 'no-reader',
  composer_sem_acesso_fotos: () => 'no-photos',
  media_changed_during_download: () => 'changed' }));

import {
  cacheUsage, clearMediaCache, deliverFile, deliverLocalFile, downloadKept, evict, isAbort, isMissing, keptCopy, keyHash, localCopy,
  MEDIA_CACHE_LIMIT, PART_SUFFIX, shareFile,
} from './mediaCache';
import { downloadedVersion, keptIsCurrent, keptKey, type KeptVersion } from './attachmentUrls';

// Guardado = arquivo na pasta e registro no índice; o nome guardado termina no nome original.
const isCached = (_uri: string, name: string) => {
  const key = [...fs.files.keys()].find((k) => k.startsWith('cache/chat-media/') && k.endsWith(`-${name}`));
  return !!key && fs.store.has(key.split('/').pop()!);
};

const URI = 'https://srv/api/sessions/s/file?path=%2Ftmp%2Frel.docx';
const H = { Authorization: 'Bearer t' };

// Resposta do pedido de um byte: ETag e tamanho total pelo Content-Range.
function probeReply(etag: string, size: number, status = 206) {
  return { status, ok: status >= 200 && status < 300, headers: new Headers({ etag, 'content-range': `bytes 0-0/${size}` }) };
}
// Download que grava `size` bytes no destino e anuncia o progresso.
const writes = (size: number): Job => async (t) => {
  t.opts.onProgress?.({ bytesWritten: size, totalBytes: size });
  fs.files.set(t.dest, { size, mtime: Date.now() });
  return t.dest;
};

const fetchMock = vi.fn();
beforeEach(() => {
  fs.files.clear(); fs.dirs.clear(); fs.jobs.length = 0; fs.tasks.length = 0; fs.restored.length = 0;
  fs.store.clear(); fs.shared.length = 0; fs.intent.mockReset(); fs.clearVideo.mockReset(); fs.platform.OS = 'android';
  fs.diag.mockReset(); fs.failIndexScan = false; fs.failPartDelete = false;
  fetchMock.mockReset();
  vi.stubGlobal('fetch', fetchMock);
});
afterEach(() => { vi.unstubAllGlobals(); vi.useRealTimers(); });

describe('localCopy', () => {
  it('baixa uma vez com progresso e reaproveita quando o arquivo não mudou no servidor', async () => {
    fetchMock.mockResolvedValue(probeReply('"a"', 100));
    fs.jobs.push(writes(100));
    const progress = vi.fn();
    const f = await localCopy(URI, H, 'rel.docx', { onProgress: progress });
    expect(f.size).toBe(100);
    expect(progress).toHaveBeenCalledWith({ written: 100, total: 100 });
    expect(fs.tasks[0].opts.headers).toEqual(H);
    expect(fetchMock.mock.calls[0][1].headers).toMatchObject({ ...H, Range: 'bytes=0-0' });
    expect(isCached(URI, 'rel.docx')).toBe(true);
    const again = await localCopy(URI, H, 'rel.docx');
    expect(again.uri).toBe(f.uri);
    expect(fs.tasks).toHaveLength(1);
    // Nenhum pedaço sobra na pasta.
    expect([...fs.files.keys()].filter((k) => k.endsWith(PART_SUFFIX))).toEqual([]);
  });

  it('o pedido de um byte é cortado depois dos cabeçalhos, mesmo quando o servidor ignora o Range', async () => {
    fetchMock.mockResolvedValue({ status: 200, ok: true, headers: new Headers({ etag: '"a"', 'content-length': '100' }) });
    fs.jobs.push(writes(100));
    await localCopy(URI, H, 'rel.docx');
    const signal = fetchMock.mock.calls[0][1].signal as AbortSignal;
    expect(signal.aborted).toBe(true);
  });

  it('Content-Length de um 200 não vale como tamanho esperado (corpo pode vir comprimido)', async () => {
    fetchMock.mockResolvedValue({ status: 200, ok: true, headers: new Headers({ etag: '"a"', 'content-length': '40' }) });
    fs.jobs.push(writes(100));
    const progress = vi.fn();
    const f = await localCopy(URI, H, 'rel.docx', { onProgress: progress });
    expect(f.size).toBe(100);
    expect(isCached(URI, 'rel.docx')).toBe(true);
    expect(progress).toHaveBeenCalledWith({ written: 100, total: 100 });
  });

  it('cancelar durante o pedido de um byte não cria o download', async () => {
    const ctl = new AbortController();
    fetchMock.mockImplementation(async () => { ctl.abort(); return probeReply('"a"', 100); });
    const err = await localCopy(URI, H, 'rel.docx', { signal: ctl.signal }).catch((e: unknown) => e);
    expect(isAbort(err)).toBe(true);
    expect(fs.tasks).toHaveLength(0);
  });

  it('cancelar no fim do download não guarda a cópia nem abre a folha', async () => {
    fs.platform.OS = 'ios';
    fetchMock.mockResolvedValue(probeReply('"a"', 100));
    const ctl = new AbortController();
    fs.jobs.push(async (t) => {
      fs.files.set(t.dest, { size: 100, mtime: Date.now() });
      ctl.abort();
      return t.dest;
    });
    const err = await shareFile(URI, H, 'rel.docx', { signal: ctl.signal }).catch((e: unknown) => e);
    expect(isAbort(err)).toBe(true);
    expect(isCached(URI, 'rel.docx')).toBe(false);
    expect([...fs.files.keys()]).toEqual([]);
    expect(fs.shared).toHaveLength(0);
  });

  it('baixa de novo quando o ETag mudou (arquivo regerado no mesmo caminho)', async () => {
    fetchMock.mockResolvedValueOnce(probeReply('"a"', 100)).mockResolvedValueOnce(probeReply('"b"', 120));
    fs.jobs.push(writes(100), writes(120));
    await localCopy(URI, H, 'rel.docx');
    const f = await localCopy(URI, H, 'rel.docx');
    expect(fs.tasks).toHaveLength(2);
    expect(f.size).toBe(120);
  });

  it('sem rede entrega a cópia guardada; sem cópia, a falha aparece', async () => {
    fetchMock.mockResolvedValueOnce(probeReply('"a"', 100));
    fs.jobs.push(writes(100));
    await localCopy(URI, H, 'rel.docx');
    fetchMock.mockRejectedValue(new TypeError('Network request failed'));
    const f = await localCopy(URI, H, 'rel.docx');
    expect(f.size).toBe(100);
    expect(fs.tasks).toHaveLength(1);
    fs.jobs.push(async () => { throw new Error('Unable to resolve host'); });
    await expect(localCopy('https://srv/outro.zip', H, 'outro.zip')).rejects.toThrow('Unable to resolve host');
  });

  it('404 sem cópia vira "não encontrado"; com cópia, a guardada continua valendo', async () => {
    fetchMock.mockResolvedValue({ status: 404, ok: false, headers: new Headers() });
    const err = await localCopy(URI, H, 'rel.docx').catch((e: unknown) => e);
    expect(isMissing(err)).toBe(true);
    expect(fs.tasks).toHaveLength(0);
    fetchMock.mockResolvedValueOnce(probeReply('"a"', 100));
    fs.jobs.push(writes(100));
    await localCopy(URI, H, 'rel.docx');
    fetchMock.mockResolvedValue({ status: 404, ok: false, headers: new Headers() });
    expect((await localCopy(URI, H, 'rel.docx')).size).toBe(100);
  });

  it('download que chega com tamanho diferente do anunciado não vira a cópia guardada', async () => {
    fetchMock.mockResolvedValue(probeReply('"a"', 100));
    fs.jobs.push(writes(60));
    await expect(localCopy(URI, H, 'rel.docx')).rejects.toThrow('failed');
    expect(isCached(URI, 'rel.docx')).toBe(false);
    expect([...fs.files.keys()]).toEqual([]);
  });

  it('Android retoma do pedaço gravado depois da queda de rede', async () => {
    vi.useFakeTimers();
    fetchMock.mockResolvedValue(probeReply('"a"', 100));
    fs.jobs.push(async (t) => {
      fs.files.set(t.dest, { size: 40, mtime: Date.now() });
      throw new Error('Download failed: Software caused connection abort');
    });
    fs.jobs.push(async (t) => {
      expect(t.resumeData).toBe('40');
      fs.files.set(t.dest, { size: 100, mtime: Date.now() });
      return t.dest;
    });
    const p = localCopy(URI, H, 'rel.docx');
    // Passa da espera de 2 s antes da retomada.
    await vi.advanceTimersByTimeAsync(3000);
    const f = await p;
    expect(f.size).toBe(100);
    expect(fs.restored).toHaveLength(1);
    // A retomada só vale para a mesma versão: o servidor devolve o arquivo inteiro se o ETag mudou.
    expect(fs.restored[0].state).toEqual({ url: URI, fileUri: fs.tasks[0].dest, isDirectory: false, headers: { ...H, 'If-Range': '"a"' }, resumeData: '40' });
    expect(fs.tasks.every((t) => t.released)).toBe(true);
  });

  it('sem ETag o pedaço não é retomado: o download recomeça do zero', async () => {
    vi.useFakeTimers();
    fetchMock.mockResolvedValue({ status: 206, ok: true, headers: new Headers({ 'content-range': 'bytes 0-0/100' }) });
    fs.jobs.push(async (t) => {
      fs.files.set(t.dest, { size: 40, mtime: Date.now() });
      throw new Error('Download failed: Software caused connection abort');
    });
    fs.jobs.push(async (t) => {
      expect(t.resumeData).toBeUndefined();
      expect(fs.files.has(t.dest)).toBe(false);
      fs.files.set(t.dest, { size: 100, mtime: Date.now() });
      return t.dest;
    });
    const p = localCopy(URI, H, 'rel.docx');
    await vi.advanceTimersByTimeAsync(3000);
    expect((await p).size).toBe(100);
    expect(fs.restored).toHaveLength(0);
    expect(fs.tasks).toHaveLength(2);
    expect(fs.tasks[1].opts.headers).toEqual(H);
  });

  it('erro HTTP no meio do download não se retoma', async () => {
    fetchMock.mockResolvedValue(probeReply('"a"', 100));
    fs.jobs.push(async (t) => { fs.files.set(t.dest, { size: 10, mtime: 0 }); throw new Error('HTTP 500'); });
    await expect(localCopy(URI, H, 'rel.docx')).rejects.toThrow('HTTP 500');
    expect(fs.restored).toHaveLength(0);
  });

  it('cancelar interrompe sem tentar de novo e sem deixar arquivo', async () => {
    fetchMock.mockResolvedValue(probeReply('"a"', 100));
    const ctl = new AbortController();
    fs.jobs.push(async (t) => {
      fs.files.set(t.dest, { size: 10, mtime: 0 });
      ctl.abort();
      const e = new Error('aborted');
      e.name = 'AbortError';
      throw e;
    });
    const err = await localCopy(URI, H, 'rel.docx', { signal: ctl.signal }).catch((e: unknown) => e);
    expect(isAbort(err)).toBe(true);
    expect(fs.restored).toHaveLength(0);
    expect([...fs.files.keys()]).toEqual([]);
  });
});

describe('falha de arrumação depois do download', () => {
  it('a limpeza que falha com a cópia já gravada não vira falha do download', async () => {
    fetchMock.mockResolvedValue(probeReply('"a"', 100));
    fs.jobs.push(writes(100), writes(10));
    fs.failIndexScan = true;
    const f = await localCopy(URI, H, 'rel.docx');
    expect(f.size).toBe(100);
    expect(isCached(URI, 'rel.docx')).toBe(true);
    const kept = await downloadKept('s1::sess::cited:/a.pdf', 'https://a.test/f', H, 'a.pdf', () => ({ size: 10, mtime: 5 }));
    expect(kept.size).toBe(10);
    expect(fs.diag).toHaveBeenCalledWith(expect.objectContaining({ evento: 'anexos.cache_falhou', codigo: 'evict_failed' }));
    expect(fs.diag).toHaveBeenCalledTimes(2);
  });

  it('o pedaço que não sai não troca o erro do download: 404 continua 404, cancelado continua cancelado', async () => {
    fs.failPartDelete = true;
    fetchMock.mockResolvedValue(probeReply('"a"', 100));
    fs.jobs.push(async (t) => { fs.files.set(t.dest, { size: 10, mtime: 0 }); throw new Error('HTTP 404'); });
    const missing = await localCopy(URI, H, 'rel.docx').catch((e: unknown) => e);
    expect(isMissing(missing)).toBe(true);

    const ctl = new AbortController();
    fs.jobs.push(async (t) => { fs.files.set(t.dest, { size: 10, mtime: 0 }); ctl.abort(); return t.dest; });
    const aborted = await downloadKept('s1::sess::cited:/b.pdf', 'https://a.test/b', H, 'b.pdf', () => ({ size: 10, mtime: 5 }), { signal: ctl.signal })
      .catch((e: unknown) => e);
    expect(isAbort(aborted)).toBe(true);
    expect(fs.diag).toHaveBeenCalledWith(expect.objectContaining({ codigo: 'part_delete_failed', detalhe: 'Error: EBUSY' }));
    expect(fs.diag).toHaveBeenCalledTimes(2);
  });
});

describe('teto e limpeza', () => {
  it('passando do teto, sai o usado há mais tempo e fica o que acabou de chegar', async () => {
    const big = Math.floor(MEDIA_CACHE_LIMIT / 2.5);
    const names = ['a.mp4', 'b.mp4', 'c.mp4'];
    for (const [i, name] of names.entries()) {
      // Onze minutos entre um e outro: o usado há menos de dez nunca sai.
      vi.setSystemTime(1000 + i * 11 * 60 * 1000);
      fetchMock.mockResolvedValueOnce(probeReply(`"${name}"`, big));
      fs.jobs.push(writes(big));
      await localCopy(`https://srv/${name}`, H, name);
    }
    vi.useRealTimers();
    expect(isCached('https://srv/a.mp4', 'a.mp4')).toBe(false);
    expect(isCached('https://srv/b.mp4', 'b.mp4')).toBe(true);
    expect(isCached('https://srv/c.mp4', 'c.mp4')).toBe(true);
  });

  it('acima do teto, o usado há menos de dez minutos fica (pode estar na folha ou no app que abriu)', () => {
    const big = Math.floor(MEDIA_CACHE_LIMIT / 2.5);
    const now = Date.now();
    const put = (key: string, minutesAgo: number) => {
      fs.files.set(`cache/chat-media/${key}`, { size: big, mtime: now });
      fs.store.set(key, JSON.stringify({ etag: null, size: big, used: now - minutesAgo * 60 * 1000 }));
    };
    put('o-velho.mp4', 30);
    put('a-um.mp4', 1);
    put('b-dois.mp4', 2);
    put('c-tres.mp4', 3);
    evict();
    expect(fs.files.has('cache/chat-media/o-velho.mp4')).toBe(false);
    expect(fs.store.has('o-velho.mp4')).toBe(false);
    for (const k of ['a-um.mp4', 'b-dois.mp4', 'c-tres.mp4']) {
      expect(fs.files.has(`cache/chat-media/${k}`)).toBe(true);
      expect(fs.store.has(k)).toBe(true);
    }
  });

  it('anexo terminado em .part é arquivo guardado; só o sufixo reservado é pedaço de download', async () => {
    const now = Date.now();
    fs.files.set('cache/chat-media/k1-backup.part', { size: 5, mtime: 0 });
    fs.store.set('k1-backup.part', JSON.stringify({ etag: null, size: 5, used: now }));
    fs.files.set(`cache/chat-media/velho${PART_SUFFIX}`, { size: 3, mtime: now - 2 * 60 * 60 * 1000 });
    fs.files.set(`cache/chat-media/novo${PART_SUFFIX}`, { size: 4, mtime: now });
    evict();
    expect(fs.files.has('cache/chat-media/k1-backup.part')).toBe(true);
    expect(fs.store.has('k1-backup.part')).toBe(true);
    expect(fs.files.has(`cache/chat-media/velho${PART_SUFFIX}`)).toBe(false);
    // Mais novo que uma hora: pode ser de um download em andamento noutra tela.
    expect(fs.files.has(`cache/chat-media/novo${PART_SUFFIX}`)).toBe(true);
    const u = await cacheUsage();
    expect(u.files).toBe(1);
    expect(u.byKind.document).toBe(5);
    // O pedaço não conta como anexo, mas aparece para o "Limpar" continuar disponível.
    expect(u.leftover).toBe(4);
    expect(u.total).toBe(5);
  });

  it('sobra sem registro (cópia de versão antiga) sai na varredura', () => {
    fs.files.set('cache/chat-media/abc-velho.docx', { size: 5, mtime: 0 });
    evict();
    expect(fs.files.size).toBe(0);
  });

  it('mede por tipo, conta o cache dos vídeos e limpa tudo', async () => {
    for (const [name, size] of [['f.png', 10], ['v.mp4', 20], ['s.m4a', 30], ['r.docx', 40]] as const) {
      fetchMock.mockResolvedValueOnce(probeReply(`"${name}"`, size));
      fs.jobs.push(writes(size));
      await localCopy(`https://srv/${name}`, H, name);
    }
    const u = await cacheUsage();
    expect(u.byKind).toEqual({ image: 10, video: 20, audio: 30, document: 40 });
    expect(u.total).toBe(100);
    expect(u.video).toBe(7);
    expect(await clearMediaCache()).toBe(true);
    expect(fs.files.size).toBe(0);
    expect(fs.store.size).toBe(0);
    expect(fs.clearVideo).toHaveBeenCalledTimes(1);
  });

  it('as conversas guardadas contam no total, e o Limpar as leva', async () => {
    fs.files.set('cache/chat-tails/s1/sess.jsonl', { size: 9, mtime: 0 });
    expect(await cacheUsage()).toMatchObject({ total: 9, files: 0 });
    await clearMediaCache();
    expect(fs.files.size).toBe(0);
  });

  it('com player vivo os arquivos saem e o cache do vídeo fica, dito em false', async () => {
    fs.clearVideo.mockRejectedValueOnce(new Error('players exist'));
    fs.files.set('cache/chat-media/x-a.png', { size: 1, mtime: 0 });
    expect(await clearMediaCache()).toBe(false);
    expect(fs.files.size).toBe(0);
  });
});

describe('entrega', () => {
  it('iOS entrega pela folha do sistema com o tipo do arquivo', async () => {
    fs.platform.OS = 'ios';
    fetchMock.mockResolvedValue(probeReply('"a"', 100));
    fs.jobs.push(writes(100));
    expect(await deliverFile(URI, H, 'rel.docx')).toBe('shared');
    expect(fs.shared).toHaveLength(1);
    expect(fs.shared[0].options).toMatchObject({
      mimeType: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
      UTI: 'org.openxmlformats.wordprocessingml.document',
    });
    expect(fs.intent).not.toHaveBeenCalled();
  });

  it('Android abre no app que lê o tipo e diz quando nenhum abre', async () => {
    fetchMock.mockResolvedValue(probeReply('"a"', 100));
    fs.jobs.push(writes(100));
    fs.intent.mockRejectedValueOnce(new Error('ActivityNotFoundException'));
    expect(await deliverFile(URI, H, 'rel.docx')).toBe('no-app');
    expect(fs.intent.mock.calls[0][1]).toMatchObject({ type: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document' });
    expect(fs.shared).toHaveLength(0);
  });

  it('arquivo vazio não é entregue', async () => {
    fetchMock.mockResolvedValue({ status: 416, ok: false, headers: new Headers({ etag: '"e"', 'content-range': 'bytes */0' }) });
    fs.jobs.push(writes(0));
    expect(await deliverFile(URI, H, 'rel.docx')).toBe('empty');
  });
});

describe('cópia guardada de "Mídia e arquivos"', () => {
  const item = { source: 'cited' as const, ref: '/tmp/out/report.pdf', eventId: 'e1' };
  const key = keptKey('s1', 'sess', item);
  const download = (version: () => KeptVersion, job: Job = writes(10)) => {
    fs.jobs.push(job);
    return downloadKept(key, 'https://a.test/f', undefined, 'report.pdf', version);
  };

  it('the key is the path only: sizes arriving later do not move the copy', () => {
    expect(key).toBe('s1::sess::cited:/tmp/out/report.pdf');
    expect(keptKey('s2', 'sess', item)).not.toBe(key);
    expect(keptKey('s1', 'other', item)).not.toBe(key);
    expect(keptKey('s1', 'sess', { ...item, eventId: 'e2' })).toBe(key);
  });

  it('conversation images with the same position in different messages keep apart; paths do not', () => {
    const image = (eventId: string) => ({ source: 'transcript' as const, ref: '0', eventId });
    expect(keptKey('s1', 'sess', image('e1'))).not.toBe(keptKey('s1', 'sess', image('e2')));
    expect(keptKey('s1', 'sess', image('e1'))).toBe(keptKey('s1', 'sess', image('e1')));
    for (const source of ['upload', 'cited', 'remote'] as const) {
      expect(keptKey('s1', 'sess', { source, ref: 'a.png', eventId: 'e1' })).toBe(keptKey('s1', 'sess', { source, ref: 'a.png', eventId: 'e2' }));
    }
  });

  it('a file that changed during the download keeps the date of the start: the copy is not current', async () => {
    let now: KeptVersion = { size: 10, mtime: 5 };
    await download(() => now, async (t) => { now = { size: 10, mtime: 6 }; return writes(10)(t); });
    expect(keptCopy(key, 'report.pdf', now)).toBeNull();
    expect(downloadedVersion({ size: null, mtime: 5 }, { size: 10, mtime: 6 })).toEqual({ size: 10, mtime: 5 });
    expect(downloadedVersion({ size: null, mtime: null }, { size: 10, mtime: 6 })).toEqual({ size: 10, mtime: 6 });
  });

  it('a date that only arrived during the download needs the same ETag before and after, or the copy is not kept', async () => {
    for (const [first, second] of [['"v1"', '"v2"'], [null, null]] as const) {
      fetchMock.mockReset();
      for (const etag of [first, second]) {
        fetchMock.mockResolvedValueOnce({ status: 206, ok: true, headers: new Headers(etag ? { etag, 'content-range': 'bytes 0-0/10' } : { 'content-range': 'bytes 0-0/10' }) });
      }
      let now: KeptVersion = { size: null, mtime: null };
      await expect(download(() => now, async (t) => { now = { size: 10, mtime: 5 }; return writes(10)(t); })).rejects.toThrow('changed');
      expect(keptCopy(key, 'report.pdf', now)).toBeNull();
      expect([...fs.files.keys()].filter((k) => k.endsWith(PART_SUFFIX))).toEqual([]);
    }
  });

  it('size and date measured during the download are stored with the copy and find it afterwards', async () => {
    // Mesmo ETag antes e depois: os bytes são da versão que a data descreve.
    fetchMock.mockResolvedValue(probeReply('"v1"', 10));
    let now: KeptVersion = { size: null, mtime: null };
    const file = await download(() => now, async (t) => { now = { size: 10, mtime: 5 }; return writes(10)(t); });
    expect(file.uri).toBe(`cache/chat-media/kept-${keyHash(key)}-report.pdf`);
    expect(keptCopy(key, 'report.pdf', { size: null, mtime: null })?.uri).toBe(file.uri);
    expect(keptCopy(key, 'report.pdf', { size: 10, mtime: 5 })?.uri).toBe(file.uri);
  });

  it('a file rewritten on the server with another date or size does not open the stale copy', async () => {
    await download(() => ({ size: 10, mtime: 5 }));
    expect(keptCopy(key, 'report.pdf', { size: 10, mtime: 6 })).toBeNull();
    expect(keptCopy(key, 'report.pdf', { size: 99, mtime: 5 })).toBeNull();
  });

  it('a copy downloaded before any measure still checks the size against its bytes', async () => {
    await download(() => ({ size: null, mtime: null }));
    expect(keptCopy(key, 'report.pdf', { size: 10, mtime: 5 })).not.toBeNull();
    expect(keptCopy(key, 'report.pdf', { size: 11, mtime: 5 })).toBeNull();
  });

  it('only what both sides know and differs discards the copy', () => {
    expect(keptIsCurrent(null, null, { size: 1, mtime: 1 })).toBe(true);
    expect(keptIsCurrent({ size: 1, mtime: 1 }, 1, { size: null, mtime: null })).toBe(true);
    expect(keptIsCurrent({ size: 1, mtime: 1 }, 1, { size: 1, mtime: 2 })).toBe(false);
    expect(keptIsCurrent({ size: null, mtime: null }, 1, { size: 2, mtime: 2 })).toBe(false);
  });

  it('the name hash is stable and wider than 32 bits', () => {
    expect(keyHash(key)).toBe(keyHash(key));
    // Duas metades de 53 bits: bem além dos ~7 caracteres base36 de um hash de 32 bits.
    expect(keyHash(key).length).toBeGreaterThan(14);
    const many = new Set(Array.from({ length: 5000 }, (_, i) => keyHash(`s1::sess::upload:f${i}.png`)));
    expect(many.size).toBe(5000);
  });

  it('baixa pelo download do cache: progresso com o tamanho conhecido e cancelamento sem deixar cópia', async () => {
    const progress = vi.fn();
    fs.jobs.push(async (t) => { t.opts.onProgress?.({ bytesWritten: 4, totalBytes: 0 }); return writes(10)(t); });
    await downloadKept(key, 'https://a.test/f', H, 'report.pdf', () => ({ size: 10, mtime: 5 }), { onProgress: progress });
    // O servidor não disse o tamanho na resposta; vale o que a tela já sabia.
    expect(progress).toHaveBeenCalledWith({ written: 4, total: 10 });
    expect(fs.tasks[0].opts.headers).toEqual(H);

    const ctl = new AbortController();
    fs.jobs.push(async (t) => { fs.files.set(t.dest, { size: 10, mtime: Date.now() }); ctl.abort(); return t.dest; });
    const other = keptKey('s1', 'sess', { ...item, ref: '/tmp/out/b.pdf' });
    const err = await downloadKept(other, 'https://a.test/b', H, 'b.pdf', () => ({ size: 10, mtime: 5 }), { signal: ctl.signal })
      .catch((e: unknown) => e);
    expect(isAbort(err)).toBe(true);
    expect(keptCopy(other, 'b.pdf', { size: 10, mtime: 5 })).toBeNull();
    expect([...fs.files.keys()].filter((k) => k.endsWith(PART_SUFFIX))).toEqual([]);
  });

  it('conta no teto e sai pela ordem de uso; abrir a cópia conta como uso', async () => {
    const big = Math.floor(MEDIA_CACHE_LIMIT / 2.5);
    vi.setSystemTime(1000);
    const kept = await download(() => ({ size: big, mtime: 1 }), writes(big));
    expect((await cacheUsage()).byKind.document).toBe(big);
    // Aberta mais tarde: fica, e sai o anexo da conversa que ninguém usou desde então.
    vi.setSystemTime(1000 + 11 * 60 * 1000);
    fetchMock.mockResolvedValueOnce(probeReply('"a"', big));
    fs.jobs.push(writes(big));
    await localCopy('https://srv/a.mp4', H, 'a.mp4');
    vi.setSystemTime(1000 + 22 * 60 * 1000);
    expect(await deliverLocalFile(kept, 'report.pdf')).toBe('opened');
    vi.setSystemTime(1000 + 33 * 60 * 1000);
    fetchMock.mockResolvedValueOnce(probeReply('"b"', big));
    fs.jobs.push(writes(big));
    await localCopy('https://srv/b.mp4', H, 'b.mp4');
    vi.useRealTimers();
    expect(keptCopy(key, 'report.pdf', { size: big, mtime: 1 })).not.toBeNull();
    expect(isCached('https://srv/a.mp4', 'a.mp4')).toBe(false);
    expect(isCached('https://srv/b.mp4', 'b.mp4')).toBe(true);
  });

  it('as pastas da versão anterior saem na limpeza', async () => {
    fs.files.set('cache/media-files/abc-report.pdf', { size: 5, mtime: 0 });
    fs.files.set('cache/media-files-version/abc.json', { size: 2, mtime: 0 });
    fs.files.set('cache/pdf-reader/x-manual.pdf/manual.pdf', { size: 4, mtime: 0 });
    await download(() => ({ size: 10, mtime: 5 }));
    expect([...fs.files.keys()].filter((k) => k.startsWith('cache/media-files') || k.startsWith('cache/pdf-reader'))).toEqual([]);
  });

  it('a cópia guardada pela versão anterior passa para o cache com a versão e continua valendo sem rede', () => {
    const old = `${keyHash(key)}-report.pdf`;
    fs.files.set(`cache/media-files/${old}`, { size: 7, mtime: 3000 });
    const versionText = JSON.stringify({ size: 7, mtime: 42 });
    fs.files.set(`cache/media-files-version/${keyHash(key)}.json`, { size: versionText.length, mtime: 3000, text: versionText });
    // Pedaço de download abandonado pela versão anterior: não vira cópia.
    fs.files.set('cache/media-files/lz3k-9f2a.part', { size: 3, mtime: 3000 });
    const kept = keptCopy(key, 'report.pdf', { size: 7, mtime: 42 });
    expect(kept?.uri).toBe(`cache/chat-media/kept-${old}`);
    expect(JSON.parse(fs.store.get(`kept-${old}`)!)).toEqual({ etag: null, size: 7, used: 3000, version: { size: 7, mtime: 42 } });
    expect([...fs.files.keys()].filter((k) => k.startsWith('cache/media-files'))).toEqual([]);
    // A versão veio junto: o arquivo trocado no servidor (outra data) deixa de valer.
    expect(keptCopy(key, 'report.pdf', { size: 7, mtime: 43 })).toBeNull();
    // A limpeza seguinte não a apaga: tem registro.
    evict();
    expect(fs.files.has(`cache/chat-media/kept-${old}`)).toBe(true);
  });
});
