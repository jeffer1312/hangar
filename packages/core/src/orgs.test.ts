import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  deleteOrgAvatar,
  forgetOrgCaches,
  getOrgMemberAvatar,
  ORG_MEMBERS_RETRY_MS,
  ORG_MEMBERS_TTL_MS,
  orgMembersCached,
  orgMembersKnown,
  rememberOrgMembers,
  subscribeOrgMembers,
  normalizeOrgJoinCode,
  orgAvatarDataUri,
  orgPhotoKey,
  orgPhotoSources,
  orgPhotoSupported,
  orgThumbnailKnown,
  orgThumbnailUri,
  uploadOrgAvatar,
} from './orgs';
import { apiFetchForServer } from './api';
import type { Server } from './servers';

vi.mock('./api', () => ({ apiFetchForServer: vi.fn() }));

const server: Server = { id: 's', label: 'Casa', baseUrl: 'http://casa:8765', token: 't' };
const fetchMock = vi.mocked(apiFetchForServer);

describe('orgPhotoSupported', () => {
  it('só com avatar_version no perfil, inclusive 0', () => {
    expect(orgPhotoSupported({})).toBe(false);
    expect(orgPhotoSupported({ avatar_version: 0 })).toBe(true);
    expect(orgPhotoSupported({ avatar_version: 3 })).toBe(true);
  });
});

describe('normalizeOrgJoinCode', () => {
  it('strips hangar://org/ deep link prefix and uppercases', () => {
    expect(normalizeOrgJoinCode('  hangar://org/org-pm82k9x4t2q1/ ')).toBe('ORG-PM82K9X4T2Q1');
    expect(normalizeOrgJoinCode('ORG-AB12CD34EF56')).toBe('ORG-AB12CD34EF56');
  });
});

describe('foto da empresa', () => {
  beforeEach(() => {
    fetchMock.mockReset();
    forgetOrgCaches();
  });

  it('miniatura antes do endereço; sem nenhuma das duas, iniciais (lista vazia)', () => {
    const url = 'https://cdn.example.com/a.png';
    expect(orgPhotoSources('acme', url, 3)).toEqual([{ kind: 'thumbnail', slug: 'acme' }, { kind: 'url', url }]);
    expect(orgPhotoSources('acme', url, 0)).toEqual([{ kind: 'url', url }]);
    expect(orgPhotoSources(null, url, 3)).toEqual([{ kind: 'url', url }]);
    expect(orgPhotoSources('acme', 'http://cdn.example.com/a.png', 0)).toEqual([]);
    expect(orgPhotoSources('acme', '  ', undefined)).toEqual([]);
    expect(orgPhotoSources('acme', null, 0)).toEqual([]);
  });

  it('a chave é a conta com a versão, qualquer que seja a empresa', () => {
    const a = orgPhotoKey('ana', { kind: 'thumbnail', slug: 'acme' }, 4);
    expect(orgPhotoKey('ana', { kind: 'thumbnail', slug: 'outra' }, 4)).toBe(a);
    expect(orgPhotoKey('ana', { kind: 'thumbnail', slug: 'acme' }, 5)).not.toBe(a);
    expect(orgPhotoKey('bia', { kind: 'thumbnail', slug: 'acme' }, 4)).not.toBe(a);
    expect(orgPhotoKey('ana', { kind: 'url', url: 'https://x/a.png' }, 4)).not.toBe(a);
  });

  it('data URI só para PNG, JPEG e WebP', () => {
    expect(orgAvatarDataUri({ content_type: 'image/png', data_base64: 'QUJD' })).toBe('data:image/png;base64,QUJD');
    expect(orgAvatarDataUri({ content_type: 'image/svg+xml', data_base64: 'QUJD' })).toBeNull();
    expect(orgAvatarDataUri({ content_type: 'image/webp', data_base64: '' })).toBeNull();
  });

  it('envio, remoção e leitura vão às rotas locais com o corpo do contrato', async () => {
    fetchMock.mockResolvedValue({ account: 'ana', avatar_version: 2 });
    await uploadOrgAvatar(server, 'image/jpeg', 'QUJD');
    expect(fetchMock).toHaveBeenLastCalledWith(server, '/api/orgs/profile/avatar',
      { method: 'PUT', body: JSON.stringify({ content_type: 'image/jpeg', data_base64: 'QUJD' }) }, 30_000);
    await deleteOrgAvatar(server);
    expect(fetchMock).toHaveBeenLastCalledWith(server, '/api/orgs/profile/avatar', { method: 'DELETE' }, 15_000);
    await getOrgMemberAvatar(server, 'acme co', 'ana');
    expect(fetchMock).toHaveBeenLastCalledWith(server, '/api/orgs/acme%20co/members/ana/avatar', undefined, 15_000);
  });

  it('miniatura buscada uma vez por conta e versão', async () => {
    const fetchAvatar = vi.fn().mockResolvedValue({ content_type: 'image/png', data_base64: 'QUJD' });
    expect(orgThumbnailKnown(server, 'ana', 1)).toBeNull();
    await expect(orgThumbnailUri(server, 'acme', 'ana', 1, fetchAvatar)).resolves.toBe('data:image/png;base64,QUJD');
    expect(orgThumbnailKnown(server, 'ana', 1)).toBe('data:image/png;base64,QUJD');
    await orgThumbnailUri(server, 'outra', 'ana', 1, fetchAvatar);
    expect(fetchAvatar).toHaveBeenCalledTimes(1);
    await orgThumbnailUri(server, 'acme', 'ana', 2, fetchAvatar);
    expect(fetchAvatar).toHaveBeenCalledTimes(2);
  });

  it('a miniatura é guardada por servidor: a mesma conta e versão noutro Connect é outra foto', async () => {
    const other: Server = { ...server, id: 'outro', baseUrl: 'http://outro:8765' };
    const fetchAvatar = vi.fn()
      .mockResolvedValueOnce({ content_type: 'image/png', data_base64: 'QUJD' })
      .mockResolvedValueOnce({ content_type: 'image/png', data_base64: 'WFla' });
    await orgThumbnailUri(server, 'acme', 'ana', 1, fetchAvatar);
    expect(orgThumbnailKnown(other, 'ana', 1)).toBeNull();
    await expect(orgThumbnailUri(other, 'acme', 'ana', 1, fetchAvatar)).resolves.toBe('data:image/png;base64,WFla');
    expect(fetchAvatar).toHaveBeenCalledTimes(2);
    expect(orgThumbnailKnown(server, 'ana', 1)).toBe('data:image/png;base64,QUJD');
    expect(orgThumbnailKnown(other, 'ana', 1)).toBe('data:image/png;base64,WFla');
  });

  it('miniatura que falha é registrada e lembrada por 60 s: a foto montada de novo não volta à rede', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    let t = 0;
    const now = () => t;
    const fetchAvatar = vi.fn()
      .mockRejectedValueOnce(Object.assign(new Error('403: fora'), { status: 403, code: 'org_forbidden' }))
      .mockResolvedValue({ content_type: 'image/png', data_base64: 'QUJD' });
    await expect(orgThumbnailUri(server, 'acme', 'bia', 1, fetchAvatar, now)).resolves.toBeNull();
    expect(warn).toHaveBeenCalledWith('org thumbnail: fetch failed', 403, 'org_forbidden');
    expect(orgThumbnailKnown(server, 'bia', 1)).toBeNull();
    t = ORG_MEMBERS_RETRY_MS - 1;
    await expect(orgThumbnailUri(server, 'acme', 'bia', 1, fetchAvatar, now)).resolves.toBeNull();
    expect(fetchAvatar).toHaveBeenCalledTimes(1);
    t = ORG_MEMBERS_RETRY_MS;
    await expect(orgThumbnailUri(server, 'acme', 'bia', 1, fetchAvatar, now)).resolves.toBe('data:image/png;base64,QUJD');
    expect(fetchAvatar).toHaveBeenCalledTimes(2);
    expect(orgThumbnailKnown(server, 'bia', 1)).toBe('data:image/png;base64,QUJD');
    warn.mockRestore();
  });

  it('miniatura em formato fora da lista também é registrada e lembrada', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const now = () => 0;
    const fetchAvatar = vi.fn().mockResolvedValue({ content_type: 'image/gif', data_base64: 'QUJD' });
    await expect(orgThumbnailUri(server, 'acme', 'caio', 1, fetchAvatar, now)).resolves.toBeNull();
    await orgThumbnailUri(server, 'acme', 'caio', 1, fetchAvatar, now);
    expect(fetchAvatar).toHaveBeenCalledTimes(1);
    expect(warn).toHaveBeenCalledWith('org thumbnail: unsupported content type', 'image/gif');
    warn.mockRestore();
  });
});

describe('orgMembersCached', () => {
  beforeEach(() => forgetOrgCaches());
  const member = (account: string, avatar_version = 0) => ({ account, display_name: null, role: 'member' as const, online: true, avatar_version });
  const reply = (members: ReturnType<typeof member>[]) => ({ org: { slug: 'acme', name: 'Acme', role: 'member' as const }, members });

  it('busca uma vez por empresa e servidor', async () => {
    const fetchMembers = vi.fn().mockResolvedValue(reply([member('ana')]));
    const [a, b] = await Promise.all([orgMembersCached(server, 'acme', fetchMembers), orgMembersCached(server, 'acme', fetchMembers)]);
    expect(a?.map((x) => x.account)).toEqual(['ana']);
    expect(b).toBe(a);
    expect(orgMembersKnown(server, 'acme')).toBe(a);
    await orgMembersCached({ ...server, id: 'outro' }, 'acme', fetchMembers);
    expect(fetchMembers).toHaveBeenCalledTimes(2);
  });

  it('falha devolve null e é lembrada por 60 s: o cabeçalho montado de novo não volta à rede', async () => {
    let t = 0;
    const now = () => t;
    const fetchMembers = vi.fn().mockRejectedValueOnce(new Error('rede')).mockResolvedValue(reply([member('bia')]));
    expect(await orgMembersCached(server, 'acme', fetchMembers, now)).toBeNull();
    expect(orgMembersKnown(server, 'acme')).toBeNull();
    t = ORG_MEMBERS_RETRY_MS - 1;
    expect(await orgMembersCached(server, 'acme', fetchMembers, now)).toBeNull();
    expect(fetchMembers).toHaveBeenCalledTimes(1);
    t = ORG_MEMBERS_RETRY_MS;
    expect((await orgMembersCached(server, 'acme', fetchMembers, now))?.[0].account).toBe('bia');
    expect(fetchMembers).toHaveBeenCalledTimes(2);
  });

  it('a lista vale 5 min; vencida, a busca seguinte relê e a anterior segue conhecida até a nova chegar', async () => {
    let t = 0;
    const now = () => t;
    const fetchMembers = vi.fn().mockResolvedValueOnce(reply([member('ana', 1)])).mockResolvedValue(reply([member('ana', 2)]));
    await orgMembersCached(server, 'acme', fetchMembers, now);
    t = ORG_MEMBERS_TTL_MS - 1;
    expect((await orgMembersCached(server, 'acme', fetchMembers, now))?.[0].avatar_version).toBe(1);
    expect(fetchMembers).toHaveBeenCalledTimes(1);
    t = ORG_MEMBERS_TTL_MS;
    const renewing = orgMembersCached(server, 'acme', fetchMembers, now);
    expect(orgMembersKnown(server, 'acme')?.[0].avatar_version).toBe(1);
    expect((await renewing)?.[0].avatar_version).toBe(2);
    expect(orgMembersKnown(server, 'acme')?.[0].avatar_version).toBe(2);
    expect(fetchMembers).toHaveBeenCalledTimes(2);
  });

  it('releitura que falha devolve a lista anterior e espera 60 s para tentar de novo', async () => {
    let t = 0;
    const now = () => t;
    const fetchMembers = vi.fn().mockResolvedValueOnce(reply([member('ana', 1)])).mockRejectedValue(new Error('rede'));
    await orgMembersCached(server, 'acme', fetchMembers, now);
    t = ORG_MEMBERS_TTL_MS;
    expect((await orgMembersCached(server, 'acme', fetchMembers, now))?.[0].avatar_version).toBe(1);
    expect(orgMembersKnown(server, 'acme')?.[0].avatar_version).toBe(1);
    t += ORG_MEMBERS_RETRY_MS - 1;
    await orgMembersCached(server, 'acme', fetchMembers, now);
    expect(fetchMembers).toHaveBeenCalledTimes(2);
  });

  it('a lista da tela Empresa também vence em 5 min', async () => {
    let t = 0;
    const now = () => t;
    const fetchMembers = vi.fn().mockResolvedValue(reply([member('ana', 3)]));
    rememberOrgMembers(server, 'acme', [member('ana', 2)], now);
    t = ORG_MEMBERS_TTL_MS - 1;
    expect((await orgMembersCached(server, 'acme', fetchMembers, now))?.[0].avatar_version).toBe(2);
    t = ORG_MEMBERS_TTL_MS;
    expect((await orgMembersCached(server, 'acme', fetchMembers, now))?.[0].avatar_version).toBe(3);
    expect(fetchMembers).toHaveBeenCalledTimes(1);
  });

  it('a lista lida pela tela Empresa substitui a guardada sem nova busca', async () => {
    const fetchMembers = vi.fn().mockResolvedValue(reply([member('ana', 1)]));
    await orgMembersCached(server, 'acme', fetchMembers);
    rememberOrgMembers(server, 'acme', [member('ana', 2)]);
    expect(orgMembersKnown(server, 'acme')?.[0].avatar_version).toBe(2);
    expect((await orgMembersCached(server, 'acme', fetchMembers))?.[0].avatar_version).toBe(2);
    expect(fetchMembers).toHaveBeenCalledTimes(1);
  });

  it('busca que falha depois da lista guardada não a apaga e entrega a guardada a quem esperava', async () => {
    let fail: (e: Error) => void = () => {};
    const fetchMembers = vi.fn().mockReturnValue(new Promise((_, reject) => { fail = reject; }));
    const pending = orgMembersCached(server, 'acme', fetchMembers);
    rememberOrgMembers(server, 'acme', [member('ana', 2)]);
    fail(new Error('rede'));
    expect((await pending)?.[0].avatar_version).toBe(2);
    expect(orgMembersKnown(server, 'acme')?.[0].avatar_version).toBe(2);
  });

  it('busca antiga que conclui depois da lista guardada entrega a guardada, não a dela', async () => {
    let answer: (r: ReturnType<typeof reply>) => void = () => {};
    const fetchMembers = vi.fn().mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    const pending = orgMembersCached(server, 'acme', fetchMembers);
    rememberOrgMembers(server, 'acme', [member('ana', 2)]);
    answer(reply([member('ana', 1)]));
    expect((await pending)?.[0].avatar_version).toBe(2);
    expect(orgMembersKnown(server, 'acme')?.[0].avatar_version).toBe(2);
  });

  it('quem acompanha a empresa recebe a lista nova da tela Empresa e a da busca, só do seu servidor e empresa', async () => {
    const seen: number[] = [];
    const stop = subscribeOrgMembers(server, 'acme', (list) => seen.push(list[0].avatar_version ?? 0));
    rememberOrgMembers(server, 'acme', [member('ana', 2)]);
    rememberOrgMembers({ ...server, id: 'outro' }, 'acme', [member('ana', 7)]);
    rememberOrgMembers(server, 'outra', [member('ana', 8)]);
    forgetOrgCaches();
    const again = subscribeOrgMembers(server, 'acme', (list) => seen.push(list[0].avatar_version ?? 0));
    await orgMembersCached(server, 'acme', vi.fn().mockResolvedValue(reply([member('ana', 3)])));
    again();
    rememberOrgMembers(server, 'acme', [member('ana', 4)]);
    stop();
    expect(seen).toEqual([2, 3]);
  });
});
