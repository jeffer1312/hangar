import { beforeEach, describe, expect, it, vi } from 'vitest';
import { redirectSystemPath } from '../../../app/+native-intent';
import { readableImage, readIncomingShare } from './incomingShare';

const system = vi.hoisted(() => ({ raw: [] as object[], resolve: vi.fn() }));
vi.mock('expo-sharing', () => ({
  getSharedPayloads: () => system.raw,
  getResolvedSharedPayloadsAsync: system.resolve,
  clearSharedPayloads: () => {},
}));
const manipulator = vi.hoisted(() => ({ render: vi.fn() }));
vi.mock('expo-image-manipulator', () => ({
  SaveFormat: { JPEG: 'jpeg' },
  ImageManipulator: { manipulate: () => ({ renderAsync: manipulator.render }) },
}));

describe('readIncomingShare', () => {
  beforeEach(() => { system.raw = []; system.resolve.mockReset(); manipulator.render.mockReset(); });

  it('sem nada compartilhado devolve nulo', async () => {
    expect(await readIncomingShare()).toBeNull();
  });

  it('link não abre a rede e vira texto', async () => {
    system.raw = [{ value: 'https://exemplo.test/a', shareType: 'url', mimeType: 'text/html' }];
    expect(await readIncomingShare()).toEqual({ files: [], text: 'https://exemplo.test/a', link: true });
    expect(system.resolve).not.toHaveBeenCalled();
  });

  it('no Android usa a cópia resolvida, com o endereço que o app consegue abrir', async () => {
    system.raw = [{ value: 'content://fotos/1', shareType: 'image', mimeType: 'image/*' }];
    system.resolve.mockResolvedValue([{ contentUri: 'file:/data/cache/IMG_1.jpg', contentMimeType: 'image/jpeg', originalName: 'IMG_1.jpg', contentSize: 12 }]);
    expect((await readIncomingShare())?.files).toEqual([
      { uri: 'file:///data/cache/IMG_1.jpg', name: 'IMG_1.jpg', mime: 'image/jpeg', kind: 'image', size: 12 },
    ]);
  });

  it('no iOS, link sem rede no meio não perde o arquivo', async () => {
    system.raw = [
      { value: 'file:///grupo/Relat%C3%B3rio.pdf', shareType: 'file', mimeType: 'application/pdf' },
      { value: 'https://exemplo.test/a', shareType: 'url', mimeType: 'text/html' },
    ];
    system.resolve.mockRejectedValue(new Error('offline'));
    expect(await readIncomingShare()).toEqual({
      files: [{ uri: 'file:///grupo/Relat%C3%B3rio.pdf', name: 'Relatório.pdf', mime: 'application/pdf', kind: 'file', size: undefined }],
      text: 'https://exemplo.test/a', link: true,
    });
  });

  it('arquivo que o Android não conseguiu copiar é falha, não anexo quebrado', async () => {
    system.raw = [{ value: 'content://docs/1', shareType: 'file', mimeType: 'application/pdf' }];
    system.resolve.mockRejectedValue(new Error('denied'));
    await expect(readIncomingShare()).rejects.toThrow('shared_file_unreadable');
  });
});

describe('readableImage', () => {
  const heic = { uri: 'file:///g/IMG_2.HEIC', name: 'IMG_2.HEIC', mime: 'image/heic', kind: 'image' as const, size: 9 };

  it('foto HEIC vira JPEG, com o nome de JPEG', async () => {
    manipulator.render.mockResolvedValue({ saveAsync: async () => ({ uri: 'file:///cache/x.jpg' }) });
    expect(await readableImage(heic)).toEqual({ uri: 'file:///cache/x.jpg', name: 'IMG_2.jpg', mime: 'image/jpeg', kind: 'image' });
  });

  it('conversão que falha manda a foto original', async () => {
    manipulator.render.mockRejectedValue(new Error('decode'));
    expect(await readableImage(heic)).toBe(heic);
  });
});

it('o endereço aberto pelo Compartilhar leva à escolha da conversa', () => {
  expect(redirectSystemPath({ path: 'hangar://expo-sharing', initial: true })).toMatch(/^\/share-to\?at=\d+$/);
});
