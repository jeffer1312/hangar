import { beforeEach, describe, expect, it, vi } from 'vitest';
import { redirectSystemPath } from '../../../app/+native-intent';
import { keepSharedFile, readIncomingShare } from './incomingShare';

const system = vi.hoisted(() => ({ raw: [] as object[], resolve: vi.fn(), missing: new Set<string>(), deleted: [] as string[] }));
vi.mock('expo-sharing', () => ({
  getSharedPayloads: () => system.raw,
  getResolvedSharedPayloadsAsync: system.resolve,
  clearSharedPayloads: () => {},
}));
vi.mock('expo-file-system', () => ({
  File: class {
    size = 12;
    constructor(public uri: string) {}
    get exists() { return !system.missing.has(this.uri); }
    delete() { system.deleted.push(this.uri); }
  },
}));
vi.mock('../../chat/draftAttachments', () => ({
  retainDraftAttachment: async (file: { uri: string }) => ({ ...file, uri: `file:///app/${file.uri.split('/').pop()}` }),
}));
const manipulator = vi.hoisted(() => ({ render: vi.fn(), release: vi.fn() }));
vi.mock('expo-image-manipulator', () => ({
  SaveFormat: { JPEG: 'jpeg' },
  ImageManipulator: { manipulate: () => ({ renderAsync: manipulator.render, release: manipulator.release }) },
}));

beforeEach(() => {
  system.raw = [];
  system.missing.clear();
  system.deleted = [];
  system.resolve.mockReset();
  manipulator.render.mockReset();
  manipulator.release.mockReset();
});

describe('readIncomingShare', () => {
  it('sem nada compartilhado devolve nulo', async () => {
    expect(await readIncomingShare()).toBeNull();
  });

  it('link vira texto sem abrir a rede', async () => {
    system.raw = [{ value: 'https://exemplo.test/a', shareType: 'url', mimeType: 'text/html' }];
    expect(await readIncomingShare()).toEqual({ files: [], text: 'https://exemplo.test/a', link: true });
    expect(system.resolve).not.toHaveBeenCalled();
  });

  it('no Android usa a cópia resolvida, com o endereço que o app consegue abrir', async () => {
    system.raw = [{ value: 'content://fotos/1', shareType: 'image', mimeType: 'image/*' }];
    system.resolve.mockResolvedValue([{ value: 'content://fotos/1', contentUri: 'file:/data/cache/IMG_1.jpg', contentMimeType: 'image/jpeg', originalName: 'IMG_1.jpg', contentSize: 0 }]);
    expect((await readIncomingShare())?.files).toEqual([
      { uri: 'file:///data/cache/IMG_1.jpg', name: 'IMG_1.jpg', mime: 'image/jpeg', kind: 'image', size: 12 },
    ]);
  });

  it('CSV do Android, que chega marcado como texto, é arquivo', async () => {
    system.raw = [{ value: 'content://docs/vendas', shareType: 'text', mimeType: 'text/csv' }];
    system.resolve.mockResolvedValue([{ value: 'content://docs/vendas', contentUri: 'file:/data/cache/vendas.csv', contentMimeType: 'text/csv', originalName: 'vendas.csv' }]);
    expect(await readIncomingShare()).toMatchObject({ text: '', files: [{ name: 'vendas.csv', kind: 'file' }] });
  });

  it('texto que fala de um arquivo continua texto', async () => {
    const value = 'file:///var/log/app.log deu permission denied';
    system.raw = [{ value, shareType: 'text', mimeType: 'text/plain' }];
    expect(await readIncomingShare()).toEqual({ files: [], text: value, link: false });
  });

  it('no iOS, arquivo com link junto não abre o link', async () => {
    system.raw = [
      { value: 'file:///grupo/Relat%C3%B3rio.pdf', shareType: 'file', mimeType: 'application/pdf' },
      { value: 'https://exemplo.test/a', shareType: 'url', mimeType: 'text/html' },
    ];
    expect(await readIncomingShare()).toEqual({
      files: [{ uri: 'file:///grupo/Relat%C3%B3rio.pdf', name: 'Relatório.pdf', mime: 'application/pdf', kind: 'file', size: 12 }],
      text: 'https://exemplo.test/a', link: true,
    });
    expect(system.resolve).not.toHaveBeenCalled();
  });

  it('cópia que falhou no Android é falha de leitura, não anexo quebrado', async () => {
    system.raw = [{ value: 'content://nuvem/1', shareType: 'file', mimeType: 'application/pdf' }];
    system.resolve.mockResolvedValue([{ value: 'content://nuvem/1', contentUri: 'file:/data/cache/a.pdf', contentMimeType: 'application/pdf', originalName: 'a.pdf' }]);
    system.missing.add('file:///data/cache/a.pdf');
    await expect(readIncomingShare()).rejects.toThrow('shared_file_unreadable');
  });
});

it('a cópia de um compartilhamento que chegou no meio não vira anexo do primeiro', async () => {
  system.raw = [{ value: 'content://fotos/1', shareType: 'image', mimeType: 'image/jpeg' }];
  system.resolve.mockResolvedValue([{ value: 'content://fotos/2', contentUri: 'file:/data/cache/IMG_2.jpg', contentMimeType: 'image/jpeg', originalName: 'IMG_2.jpg' }]);
  await expect(readIncomingShare()).rejects.toThrow('shared_file_unreadable');
});

describe('keepSharedFile', () => {
  const heic = { uri: 'file:///g/IMG_2.HEIC', name: 'IMG_2.HEIC', mime: 'image/heic', kind: 'image' as const, size: 9 };

  it('foto HEIC é guardada em JPEG, e nada fica na memória nem no cache', async () => {
    const release = vi.fn();
    manipulator.render.mockResolvedValue({ release, saveAsync: async () => ({ uri: 'file:///cache/x.jpg' }) });
    expect(await keepSharedFile(heic)).toEqual({ uri: 'file:///app/x.jpg', name: 'IMG_2.jpg', mime: 'image/jpeg', kind: 'image', size: 12 });
    expect(release).toHaveBeenCalledOnce();
    expect(manipulator.release).toHaveBeenCalledOnce();
    expect(system.deleted).toEqual(['file:///cache/x.jpg']);
  });

  it('conversão que falha guarda a foto original', async () => {
    manipulator.render.mockRejectedValue(new Error('decode'));
    expect(await keepSharedFile(heic)).toEqual({ ...heic, uri: 'file:///app/IMG_2.HEIC' });
  });
});

it('o endereço aberto pelo Compartilhar leva à escolha da conversa', () => {
  expect(redirectSystemPath({ path: 'hangar://expo-sharing', initial: true })).toMatch(/^\/share-to\?at=\d+$/);
});
