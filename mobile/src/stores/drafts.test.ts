import { beforeEach, describe, expect, it, vi } from 'vitest';
import { prefs } from './prefs';
import {
  clearDraft, clearRecoverableDraft, deliveredDraft, readDraft, readRecoverableDraft, resolveDraftTranscript, reusableUploadPath, withoutUpload,
  writeDraft, writeRecoverableDraft,
  readDictation, writeDictation, clearDictation, finishDictation, recoverDictation, associateDictationTranscript,
  setDictationInFlight, applyReadyDictation, removeDraftRecording, sameLifeOwner,
  adoptRenamedDrafts, moveDrafts, retireDraft, dictationNumber, keepRecoverable, restoreDraftRecording, segmentsOf, placeAfterSwap, withDictationVersion,
} from './drafts';
import type { ConversationDraft, DraftAttachment, DictationDraft } from './drafts';
import { chatScreen, savePending, usePendingDictations } from './pendingDictations';

const { memory } = vi.hoisted(() => ({ memory: new Map<string, string>() }));
vi.mock('react-native-mmkv', () => ({
  createMMKV: () => ({
    getString: (key: string) => memory.get(key),
    set: (key: string, value: string) => { memory.set(key, value); },
    remove: (key: string) => { memory.delete(key); },
    getAllKeys: () => [...memory.keys()],
  }),
}));

function draft(overrides: Partial<ConversationDraft> = {}): ConversationDraft {
  return {
    version: 1, text: 'Mensagem atual', revision: 3, transcript: '/sessions/original.jsonl',
    attachments: [], submission: null, ...overrides,
  };
}

describe('drafts', () => {
  beforeEach(() => { memory.clear(); vi.restoreAllMocks(); });

  it('retorna ausência sem criar rascunho', () => {
    expect(readDraft('linux', 'sessao')).toBeNull();
    expect(memory.size).toBe(0);
  });

  it('restaura após remontar o módulo e isola servidor e sessão', async () => {
    writeDraft('linux', 'sessao', draft({ text: 'Linux' }));
    writeDraft('windows', 'sessao', draft({ text: 'Windows', transcript: 'F:\\sessions\\chat.jsonl' }));
    writeDraft('linux', 'outra', draft({ text: 'Outra' }));
    vi.resetModules();
    const reopened = await import('./drafts');
    expect(reopened.readDraft('linux', 'sessao')?.text).toBe('Linux');
    expect(reopened.readDraft('windows', 'sessao')?.transcript).toBe('F:\\sessions\\chat.jsonl');
    expect(reopened.readDraft('linux', 'outra')?.text).toBe('Outra');
    expect(reopened.readDraft('other', 'sessao')).toBeNull();
    expect(memory.has('draft.v1:linux::sessao')).toBe(true);
  });

  it('restaura envio interrompido como incerto preservando texto novo e sua revisão', () => {
    const value = draft({
      text: 'Texto posterior', revision: 4,
      submission: { text: 'Snapshot enviado', draftRevision: 3, status: 'sending' },
    });
    writeDraft('linux', 'sessao', value);
    expect(readDraft('linux', 'sessao')).toEqual({
      ...value, submission: { text: 'Snapshot enviado', draftRevision: 3, status: 'unknown' },
    });
    expect(value.submission?.status).toBe('sending');
  });

  it.each(['unknown', 'rejected'] as const)('preserva snapshot %s sem substituir texto de mesma grafia e revisão nova', (status) => {
    const value = draft({
      text: 'Mesmo texto', revision: 4,
      submission: { text: 'Mesmo texto', draftRevision: 3, status },
    });
    writeDraft('linux', 'sessao', value);
    expect(readDraft('linux', 'sessao')).toEqual(value);
  });

  it('persiste anexo e caminho de upload na identidade original', () => {
    writeDraft('linux', 'sessao', draft({ attachments: [{
      uri: 'file:///app/drafts/photo.jpg', name: 'photo.jpg', mime: 'image/jpeg',
      kind: 'image', uploadedPath: '/uploads/photo.jpg',
    }, { uri: 'file:///app/drafts/nota.txt', name: 'nota.txt', mime: 'text/plain', kind: 'file' }] }));
    expect(readDraft('linux', 'sessao')?.attachments).toEqual([{
      uri: 'file:///app/drafts/photo.jpg', name: 'photo.jpg', mime: 'image/jpeg',
      kind: 'image', uploadedPath: '/uploads/photo.jpg',
    }, { uri: 'file:///app/drafts/nota.txt', name: 'nota.txt', mime: 'text/plain', kind: 'file' }]);
    expect(readDraft('other', 'sessao')).toBeNull();
  });

  it('lê o rascunho gravado com um anexo só como lista', () => {
    const photo = { uri: 'file:///app/drafts/photo.jpg', name: 'photo.jpg', mime: 'image/jpeg', kind: 'image' };
    const { attachments: _none, ...legacy } = draft();
    memory.set('draft.v1:linux::sessao', JSON.stringify({ ...legacy, attachment: photo }));
    expect(readDraft('linux', 'sessao')?.attachments).toEqual([photo]);
    memory.set('draft.v1:linux::sessao', JSON.stringify({ ...legacy, attachment: null }));
    expect(readDraft('linux', 'sessao')?.attachments).toEqual([]);
  });

  it('resolver identidade sem rascunho não cria dados locais', () => {
    expect(resolveDraftTranscript('linux', 'sessao', '/sessions/new.jsonl'))
      .toEqual({ draft: null, recoverable: null });
    expect(readDraft('linux', 'sessao')).toBeNull();
  });

  it('jsonl ainda desconhecido mantém a identidade conhecida e não recria a sessão', () => {
    const value = draft();
    writeDraft('linux', 'sessao', value);
    expect(resolveDraftTranscript('linux', 'sessao', null))
      .toEqual({ draft: value, recoverable: null });
    expect(readDraft('linux', 'sessao')?.transcript).toBe('/sessions/original.jsonl');
  });

  it('primeiro jsonl associa o rascunho provisório sem perder anexo, revisão ou snapshot', () => {
    const value = draft({
      transcript: null, revision: 4,
      attachments: [{ uri: 'file:///app/drafts/a', name: 'a', mime: 'text/plain', kind: 'file' }],
      submission: { text: 'Snapshot anterior', draftRevision: 3, status: 'rejected' },
    });
    writeDraft('linux', 'sessao', value);
    expect(resolveDraftTranscript('linux', 'sessao', null))
      .toEqual({ draft: value, recoverable: null });
    const associated = { ...value, transcript: '/sessions/first.jsonl' };
    expect(resolveDraftTranscript('linux', 'sessao', '/sessions/first.jsonl'))
      .toEqual({ draft: associated, recoverable: null });
    expect(readDraft('linux', 'sessao')).toEqual(associated);
  });

  it('mesmo jsonl mantém rascunho sem exigir nova gravação', () => {
    const value = draft();
    writeDraft('linux', 'sessao', value);
    vi.spyOn(prefs, 'set').mockImplementationOnce(() => { throw new Error('storage unavailable'); });
    expect(resolveDraftTranscript('linux', 'sessao', '/sessions/original.jsonl'))
      .toEqual({ draft: value, recoverable: null });
  });

  it('jsonl diferente conserva o anterior para recuperação e não o restaura na sessão recriada', () => {
    const value = draft({ submission: { text: 'Snapshot anterior', draftRevision: 2, status: 'unknown' } });
    writeDraft('linux', 'sessao', value);
    const raw = memory.get('draft.v1:linux::sessao');
    expect(resolveDraftTranscript('linux', 'sessao', '/sessions/recreated.jsonl'))
      .toEqual({ draft: null, recoverable: value });
    expect(memory.get('draft.v1:linux::sessao')).toBe(raw);
    expect(resolveDraftTranscript('linux', 'sessao', '/sessions/original.jsonl'))
      .toEqual({ draft: value, recoverable: null });
  });

  it('outra vida com o mesmo nome e sem transcript (Antigravity) não herda o rascunho da sessão Claude anterior', () => {
    const claude = draft({ text: 'digitado no Claude', life: 'k:claude-velha' });
    writeDraft('linux', 'sessao', claude);
    expect(resolveDraftTranscript('linux', 'sessao', null, 'k:antigravity-nova:g:1'))
      .toEqual({ draft: null, recoverable: claude });
    expect(readDraft('linux', 'sessao')).toEqual(claude);
  });

  it('a vida chega depois: associa sem trocar o rascunho, e a geração nova da mesma chave continua dele', () => {
    const owner = `k:${'a'.repeat(32)}`;
    const value = draft({ transcript: null });
    writeDraft('linux', 'sessao', value);
    const associated = { ...value, life: `${owner}:g:1` };
    expect(resolveDraftTranscript('linux', 'sessao', null, `${owner}:g:1`)).toEqual({ draft: associated, recoverable: null });
    expect(readDraft('linux', 'sessao')).toEqual(associated);
    expect(resolveDraftTranscript('linux', 'sessao', null, `${owner}:g:2`)).toEqual({ draft: associated, recoverable: null });
    expect(resolveDraftTranscript('linux', 'sessao', null, `k:${'b'.repeat(32)}:g:1`)).toEqual({ draft: null, recoverable: associated });
  });

  it('reabrir a mesma conversa troca a vida e mantém o rascunho, que passa a guardar a vida nova', () => {
    const value = draft({ transcript: '/sessions/original.jsonl', life: 't:111' });
    writeDraft('linux', 'sessao', value);
    const reopened = { ...value, life: 't:222' };
    expect(resolveDraftTranscript('linux', 'sessao', '/sessions/original.jsonl', 't:222')).toEqual({ draft: reopened, recoverable: null });
    expect(readDraft('linux', 'sessao')).toEqual(reopened);
    expect(resolveDraftTranscript('linux', 'sessao', '/sessions/other.jsonl', 't:222')).toEqual({ draft: null, recoverable: reopened });
  });

  it('a mesma vida conta outra geração da mesma chave; vidas diferentes não', () => {
    const owner = `k:${'a'.repeat(32)}`;
    expect(sameLifeOwner(`${owner}:g:1`, `${owner}:g:2`)).toBe(true);
    expect(sameLifeOwner(`${owner}:g:1`, `k:${'b'.repeat(32)}:g:1`)).toBe(false);
    expect(sameLifeOwner('t:1', 't:2')).toBe(false);
    expect(sameLifeOwner(undefined, undefined)).toBe(true);
    expect(sameLifeOwner('t:1', undefined)).toBe(false);
  });

  it('rascunho recuperável tem chave própria por servidor e sessão, sem tocar a principal', () => {
    const current = draft({ text: 'Sessão nova', transcript: '/sessions/recreated.jsonl' });
    const old = draft({ text: 'Sessão morta' });
    writeDraft('linux', 'sessao', current);
    writeRecoverableDraft('linux', 'sessao', old);
    expect(readRecoverableDraft('linux', 'sessao')).toEqual(old);
    expect(readRecoverableDraft('windows', 'sessao')).toBeNull();
    expect(readDraft('linux', 'sessao')).toEqual(current);
    clearRecoverableDraft('linux', 'sessao');
    expect(readRecoverableDraft('linux', 'sessao')).toBeNull();
    expect(readDraft('linux', 'sessao')).toEqual(current);
  });

  it('associação que não foi guardada expõe falha e mantém rascunho provisório recuperável', () => {
    const value = draft({ transcript: null });
    writeDraft('linux', 'sessao', value);
    vi.spyOn(prefs, 'set').mockImplementationOnce(() => { throw new Error('storage unavailable'); });
    expect(() => resolveDraftTranscript('linux', 'sessao', '/sessions/first.jsonl')).toThrow();
    expect(readDraft('linux', 'sessao')).toEqual(value);
  });

  it.each(['', '{"text":"private text"', 'null', '[]', '{}',
    JSON.stringify(draft({ version: 2 as 1 })),
    JSON.stringify(draft({ revision: -1 })),
    JSON.stringify(draft({ revision: 1.5 })),
    JSON.stringify(draft({ transcript: 4 as unknown as string })),
    JSON.stringify(draft({ submission: { text: 'private text', draftRevision: 3, status: 'sent' as 'sending' } })),
    JSON.stringify(draft({ attachments: [{ uri: '', name: 'a', mime: 'text/plain', kind: 'file' }] })),
  ])('expõe erro recuperável sem apagar ou incluir dados inválidos no erro: %s', (raw) => {
    memory.set('draft.v1:linux::sessao', raw);
    let failure: unknown;
    try { readDraft('linux', 'sessao'); } catch (error) { failure = error; }
    expect(failure).toBeInstanceOf(Error);
    expect(String(failure)).not.toContain('private text');
    expect(memory.get('draft.v1:linux::sessao')).toBe(raw);
  });

  it('grava somente os campos do contrato, inclusive dentro do anexo e snapshot', () => {
    const value = { ...draft(), token: 'private-token', attachments: [{
      uri: 'file:///app/drafts/a', name: 'a', mime: 'text/plain', kind: 'file' as const,
      token: 'private-token',
    }], submission: { text: 'Snapshot', draftRevision: 2, status: 'rejected' as const, token: 'private-token' } };
    writeDraft('linux', 'sessao', value);
    expect(memory.get('draft.v1:linux::sessao')).not.toContain('private-token');
    memory.set('draft.v1:linux::sessao', JSON.stringify(value));
    expect(readDraft('linux', 'sessao')).toEqual({
      ...draft(), attachments: [{ uri: 'file:///app/drafts/a', name: 'a', mime: 'text/plain', kind: 'file' }],
      submission: { text: 'Snapshot', draftRevision: 2, status: 'rejected' },
    });
  });

  it('erro de leitura não vira rascunho ausente nem expõe o erro bruto', () => {
    vi.spyOn(prefs, 'getString').mockImplementationOnce(() => { throw new Error('private storage path'); });
    expect(() => readDraft('linux', 'sessao')).toThrow();
    vi.spyOn(prefs, 'getString').mockImplementationOnce(() => { throw new Error('private storage path'); });
    expect(() => readDraft('linux', 'sessao')).not.toThrow('private storage path');
  });

  it('falha de gravação preserva o rascunho anterior e interrompe o chamador', () => {
    writeDraft('linux', 'sessao', draft());
    vi.spyOn(prefs, 'set').mockImplementationOnce(() => { throw new Error('private storage path'); });
    expect(() => writeDraft('linux', 'sessao', draft({ text: 'Novo' }))).toThrow();
    expect(readDraft('linux', 'sessao')?.text).toBe('Mensagem atual');
  });

  it('recusa dados inválidos antes de substituir rascunho válido', () => {
    writeDraft('linux', 'sessao', draft());
    expect(() => writeDraft('linux', 'sessao', draft({ revision: -1 }))).toThrow();
    expect(readDraft('linux', 'sessao')?.revision).toBe(3);
  });

  it('limpa somente a conversa pedida, preservando outros dados locais', () => {
    writeDraft('linux', 'sessao', draft());
    writeDraft('windows', 'sessao', draft({ text: 'Windows' }));
    memory.set('appearance', 'glass');
    clearDraft('linux', 'sessao');
    expect(readDraft('linux', 'sessao')).toBeNull();
    expect(readDraft('windows', 'sessao')?.text).toBe('Windows');
    expect(memory.get('appearance')).toBe('glass');
  });

  it('falha ao limpar conserva o rascunho e interrompe o chamador', () => {
    writeDraft('linux', 'sessao', draft());
    vi.spyOn(prefs, 'remove').mockImplementationOnce(() => { throw new Error('private storage path'); });
    expect(() => clearDraft('linux', 'sessao')).toThrow();
    expect(readDraft('linux', 'sessao')?.text).toBe('Mensagem atual');
  });
});

describe('upload do anexo', () => {
  const target = { serverId: 'linux', name: 'sessao', transcript: '/sessions/original.jsonl' };
  const attachment: DraftAttachment = {
    uri: 'file:///doc/draft-attachments/1-1.png', name: 'foto.png', mime: 'image/png', kind: 'image',
    uploadedPath: '/uploads/foto.png', uploadedFor: target,
  };

  beforeEach(() => { memory.clear(); });

  it('reabrir conserva arquivo, caminho enviado e destino', () => {
    writeDraft('linux', 'sessao', draft({ attachments: [attachment] }));
    const reopened = readDraft('linux', 'sessao')!.attachments[0];
    expect(reopened).toEqual(attachment);
    expect(reusableUploadPath(reopened, target)).toBe('/uploads/foto.png');
  });

  it('reaproveita upload feito antes de a sessão ter transcript', () => {
    expect(reusableUploadPath({ ...attachment, uploadedFor: { ...target, transcript: null } }, target)).toBe('/uploads/foto.png');
  });

  it.each([
    ['outro servidor', { ...target, serverId: 'windows' }],
    ['outra sessão', { ...target, name: 'outra' }],
    ['sessão recriada', { ...target, transcript: '/sessions/nova.jsonl' }],
  ])('%s não herda o caminho', (_caso, other) => {
    expect(reusableUploadPath(attachment, other)).toBeNull();
  });

  it('sem destino gravado não reaproveita, e withoutUpload apaga caminho e destino', () => {
    expect(reusableUploadPath({ ...attachment, uploadedFor: undefined }, target)).toBeNull();
    const bare = withoutUpload(attachment);
    expect(bare).toEqual({ uri: attachment.uri, name: 'foto.png', mime: 'image/png', kind: 'image' });
    expect(reusableUploadPath(bare, target)).toBeNull();
  });

  it('envio incerto que chegou tira o aviso, o texto devolvido e o anexo enviado, e deixa o colado depois', () => {
    const later: DraftAttachment = { uri: 'file:///doc/draft-attachments/2-2.png', name: 'nova.png', mime: 'image/png', kind: 'image' };
    const sent = draft({ text: 'olha isso', revision: 5, attachments: [attachment, later],
      submission: { text: 'olha isso — 📎 imagem: /uploads/foto.png', typed: 'olha isso', draftRevision: 3, status: 'unknown' } });
    expect(deliveredDraft(sent)).toMatchObject({ text: '', revision: 6, attachments: [later], submission: null });
  });

  it('envio incerto que chegou não apaga o que a pessoa digitou depois', () => {
    const sent = draft({ text: 'outra coisa', submission: { text: 'olha isso', typed: 'olha isso', draftRevision: 3, status: 'unknown' } });
    expect(deliveredDraft(sent)).toMatchObject({ text: 'outra coisa', submission: null });
  });
});

describe('ditado conservado na origem', () => {
  const audio: DraftAttachment = { uri: 'file:///doc/draft-attachments/1-1.m4a', name: 'ditado.m4a', mime: 'audio/m4a', kind: 'file' };
  const voice = (patch: Partial<DictationDraft> = {}): DictationDraft => ({
    version: 1, id: 'recording-1', audio, transcript: '/sessions/original.jsonl',
    draftRevision: 3, before: 'Mensagem atual', motivo: 'silencio', status: 'pending',
    text: '', raw: '', issue: '', ...patch,
  });
  beforeEach(() => { memory.clear(); vi.restoreAllMocks(); });

  it('acrescenta gravações, restaura a lista e remove uma sem alterar o texto', async () => {
    writeDraft('linux', 'sessao', draft());
    writeDictation('linux', 'sessao', voice());
    finishDictation('linux', 'sessao', 'recording-1',
      { text: 'Primeiro áudio', raw: '', issue: '', serverPath: '/uploads/primeiro.m4a' }, true);
    writeDictation('linux', 'sessao', voice({ id: 'recording-2', draftRevision: 4 }));
    finishDictation('linux', 'sessao', 'recording-2',
      { text: 'Segundo áudio', raw: '', issue: '', serverPath: '/uploads/segundo.m4a' }, true);
    vi.resetModules();
    const reopened = await import('./drafts');
    expect(reopened.readDraft('linux', 'sessao')?.recordings).toEqual([
      { id: 'recording-1', serverPath: '/uploads/primeiro.m4a' },
      { id: 'recording-2', serverPath: '/uploads/segundo.m4a' },
    ]);
    const before = readDraft('linux', 'sessao')!;
    const after = removeDraftRecording('linux', 'sessao', 'recording-1');
    expect(after?.recordings).toEqual([{ id: 'recording-2', serverPath: '/uploads/segundo.m4a' }]);
    expect(after?.text).toBe('Mensagem atual Primeiro áudio Segundo áudio');
    expect(after?.revision).toBe(before.revision);
    expect(readDraft('linux', 'sessao')).toEqual(after);
  });

  // Dois ditados sobre "Mensagem atual".
  const twoDictations = () => {
    writeDraft('linux', 'sessao', draft());
    writeDictation('linux', 'sessao', voice({ durationMs: 62_000 }));
    finishDictation('linux', 'sessao', 'recording-1',
      { text: 'Primeiro áudio', raw: 'primeiro', issue: '', serverPath: '/uploads/primeiro.m4a', applied: 'prosa' }, true);
    writeDictation('linux', 'sessao', voice({ id: 'recording-2', draftRevision: 4 }));
    finishDictation('linux', 'sessao', 'recording-2',
      { text: 'Segundo áudio', raw: '', issue: '', serverPath: '/uploads/segundo.m4a' }, true);
    return readDraft('linux', 'sessao')!;
  };
  const spoken = (value: ConversationDraft) => segmentsOf(value).map((s) => [s.id, value.text.slice(s.start, s.end)]);

  it('reabrir conserva o trecho, o número, a duração e as versões de cada ditado', async () => {
    twoDictations();
    vi.resetModules();
    const reopened = (await import('./drafts')).readDraft('linux', 'sessao')!;
    expect(spoken(reopened)).toEqual([['recording-1', 'Primeiro áudio'], ['recording-2', 'Segundo áudio']]);
    expect(reopened.dictations).toMatchObject([
      { id: 'recording-1', number: 1, durationMs: 62_000, raw: 'primeiro', applied: 'prosa', versions: { cru: 'primeiro', prosa: 'Primeiro áudio' } },
      { id: 'recording-2', number: 2 },
    ]);
  });

  it('tirar com o texto leva só o trecho dele; desfazer devolve tudo', () => {
    const before = twoDictations();
    const after = removeDraftRecording('linux', 'sessao', 'recording-1', true)!;
    expect(after.text).toBe('Mensagem atual Segundo áudio');
    expect(after.revision).toBeGreaterThan(before.revision);
    expect(spoken(after)).toEqual([['recording-2', 'Segundo áudio']]);
    // O que ficou mantém o número que a pessoa já viu.
    expect(dictationNumber(after, 'recording-2')).toBe(2);
    const restored = restoreDraftRecording('linux', 'sessao', before);
    expect(restored).toMatchObject({ text: before.text, spans: before.spans, dictations: before.dictations, recordings: before.recordings });
    expect(restored.revision).toBeGreaterThan(after.revision);
    expect(readDraft('linux', 'sessao')).toEqual(restored);
  });

  it.each([
    ['antes do trecho', 5, 5],
    ['dentro do trecho trocado', 20, 17],
    ['no fim do trecho trocado', 29, 17],
    ['no começo do ditado seguinte', 30, 18],
    ['dentro do ditado seguinte', 35, 23],
  ])('cursor %s fica no mesmo ponto do texto quando a versão muda', (_where, at, expected) => {
    const before = twoDictations();
    const after = withDictationVersion(before, 'recording-1', 'limpar', 'Um');
    expect(after.text).toBe('Mensagem atual Um Segundo áudio');
    expect(placeAfterSwap(at, before, after)).toBe(expected);
  });

  it('desfazer devolve também o rascunho que ficou vazio e foi apagado', () => {
    writeDraft('linux', 'sessao', draft({ text: '' }));
    writeDictation('linux', 'sessao', voice({ before: '' }));
    finishDictation('linux', 'sessao', 'recording-1', { text: 'Só a fala', raw: '', issue: '', serverPath: '/uploads/a.m4a' }, true);
    const before = readDraft('linux', 'sessao')!;
    expect(removeDraftRecording('linux', 'sessao', 'recording-1', true)).toBeNull();
    expect(readDraft('linux', 'sessao')).toBeNull();
    restoreDraftRecording('linux', 'sessao', before);
    expect(readDraft('linux', 'sessao')).toMatchObject({ text: 'Só a fala', recordings: before.recordings });
  });

  it('texto trocado sem levar os trechos deixa de localizá-los, e nada do texto sai', () => {
    const changed = { ...twoDictations(), text: 'Mensagem trocada por inteiro' };
    writeDraft('linux', 'sessao', changed);
    expect(segmentsOf(readDraft('linux', 'sessao'))).toEqual([]);
    expect(removeDraftRecording('linux', 'sessao', 'recording-1', true)?.text).toBe('Mensagem trocada por inteiro');
  });

  it('rascunho de antes dos trechos abre, numera pela ordem e não localiza texto', () => {
    memory.set('draft.v1:linux::sessao', JSON.stringify(draft({ text: 'fala antiga',
      recordings: [{ id: 'a', serverPath: '/uploads/a.m4a' }, { id: 'b', serverPath: '/uploads/b.m4a' }] })));
    const old = readDraft('linux', 'sessao')!;
    expect(old.text).toBe('fala antiga');
    expect(segmentsOf(old)).toEqual([]);
    expect(dictationNumber(old, 'b')).toBe(2);
  });

  it('dois rascunhos guardados que se juntam mantêm os trechos e continuam a numeração', () => {
    const one = (id: string, text: string, revision: number): ConversationDraft => draft({ text, revision,
      spans: { text, list: [{ id, start: 0, end: text.length, typed: [], joined: false }] }, recordings: [{ id, serverPath: `/uploads/${id}.m4a` }],
      dictations: [{ id, number: 1, raw: '', applied: 'cru', versions: { cru: text } }] });
    writeRecoverableDraft('linux', 'sessao', one('a', 'fala um', 2));
    const joined = keepRecoverable('linux', 'sessao', one('b', 'fala dois', 5));
    expect(spoken(joined)).toEqual([['a', 'fala um'], ['b', 'fala dois']]);
    expect(joined.dictations?.map((d) => d.number)).toEqual([1, 2]);
  });

  it('tirar o último áudio de um rascunho sem texto apaga o rascunho', () => {
    writeDraft('linux', 'sessao', draft({ text: '', recordings: [{ id: 'recording-1', serverPath: '/uploads/a.m4a' }] }));
    expect(removeDraftRecording('linux', 'sessao', 'recording-1')).toBeNull();
    expect(readDraft('linux', 'sessao')).toBeNull();
    // Sessão recriada não herda um rascunho vazio para recuperar.
    expect(resolveDraftTranscript('linux', 'sessao', '/sessions/recriada.jsonl')).toEqual({ draft: null, recoverable: null });
  });

  it('reabrir conserva áudio sem repetir automaticamente um POST pendente', async () => {
    writeDictation('linux', 'sessao', voice());
    vi.resetModules();
    const reopened = await import('./drafts');
    expect(reopened.readDictation('linux', 'sessao')).toMatchObject({ audio, status: 'failed' });
    expect(reopened.readDictation('windows', 'sessao')).toBeNull();
    expect(reopened.readDictation('linux', 'outra')).toBeNull();
  });

  it('POST vivo neste processo continua pendente; sem ele, reabrir oferece repetir', () => {
    writeDictation('linux', 'sessao', voice());
    setDictationInFlight('linux', 'sessao', 'recording-1', true);
    expect(readDictation('linux', 'sessao')?.status).toBe('pending');
    setDictationInFlight('linux', 'sessao', 'recording-1', false);
    expect(readDictation('linux', 'sessao')?.status).toBe('failed');
  });

  it('ditado pronto com rascunho intacto entra no fim, separado por espaço, e sai do armazenamento', () => {
    writeDraft('linux', 'sessao', draft());
    writeDictation('linux', 'sessao', voice({ status: 'ready', text: 'Ditado limpo', raw: 'cru' }));
    const result = applyReadyDictation('linux', 'sessao', '/sessions/original.jsonl');
    expect(result?.draft).toMatchObject({ text: 'Mensagem atual Ditado limpo', revision: 4, dictationId: 'recording-1' });
    expect(readDictation('linux', 'sessao')).toBeNull();
  });

  it.each([
    ['rascunho editado', draft({ text: 'Outro', revision: 4 }), '/sessions/original.jsonl'],
    ['sessão recriada', draft(), '/sessions/new.jsonl'],
    ['jsonl ainda desconhecido', draft(), null],
  ])('%s não insere sozinho e mantém o ditado pronto', (_reason, current, transcript) => {
    writeDraft('linux', 'sessao', current);
    writeDictation('linux', 'sessao', voice({ status: 'ready', text: 'Ditado' }));
    expect(applyReadyDictation('linux', 'sessao', transcript)).toBeNull();
    expect(readDraft('linux', 'sessao')).toEqual(current);
    expect(readDictation('linux', 'sessao')?.status).toBe('ready');
  });

  it('ditado pronto de outra sessão com o mesmo nome não entra no campo da nova; na mesma, entra', () => {
    const old = draft({ transcript: null, life: `k:${'a'.repeat(32)}:g:1` });
    writeDraft('linux', 'sessao', old);
    writeDictation('linux', 'sessao', voice({ status: 'ready', text: 'Ditado', transcript: null }));
    expect(applyReadyDictation('linux', 'sessao', null, `k:${'b'.repeat(32)}:g:1`)).toBeNull();
    expect(readDraft('linux', 'sessao')).toEqual(old);
    expect(applyReadyDictation('linux', 'sessao', null, `k:${'a'.repeat(32)}:g:2`)?.draft?.text).toBe('Mensagem atual Ditado');
  });

  it('ditado novo não grava por cima de um POST vivo da mesma conversa', () => {
    writeDictation('linux', 'sessao', voice());
    setDictationInFlight('linux', 'sessao', 'recording-1', true);
    expect(() => writeDictation('linux', 'sessao', voice({ id: 'recording-2' }))).toThrow();
    expect(readDictation('linux', 'sessao')?.id).toBe('recording-1');
    // O próprio POST continua podendo atualizar o seu registro.
    writeDictation('linux', 'sessao', voice({ serverPath: '/up/sess/ditado-1.m4a' }));
    expect(readDictation('linux', 'sessao')?.serverPath).toBe('/up/sess/ditado-1.m4a');
    setDictationInFlight('linux', 'sessao', 'recording-1', false);
    writeDictation('linux', 'sessao', voice({ id: 'recording-2' }));
    expect(readDictation('linux', 'sessao')?.id).toBe('recording-2');
  });

  it('resposta no contexto original insere texto preservando anexo e snapshot', () => {
    const attachment = { uri: 'file:///foto.png', name: 'foto.png', mime: 'image/png', kind: 'image' as const };
    writeDraft('linux', 'sessao', draft({ attachments: [attachment], submission: { text: 'Anterior', draftRevision: 2, status: 'unknown' } }));
    writeDictation('linux', 'sessao', voice());
    const result = finishDictation('linux', 'sessao', 'recording-1', { text: 'Ditado limpo', raw: 'Ditado cru', issue: '' }, true);
    expect(result.draft).toMatchObject({ text: 'Mensagem atual Ditado limpo', revision: 4, attachments: [attachment],
      submission: { text: 'Anterior', draftRevision: 2, status: 'unknown' } });
    expect(readDictation('linux', 'sessao')).toBeNull();
  });

  it.each([
    ['desmontagem', false, draft()],
    ['edição durante transcrição', true, draft({ text: 'Texto novo', revision: 4 })],
    ['recriação com mesmo nome', true, draft({ transcript: '/sessions/new.jsonl', text: 'Sessão nova' })],
  ])('%s conserva resultado recuperável sem inserir nem limpar outro texto', (_reason, active, current) => {
    writeDraft('linux', 'sessao', current);
    writeDraft('windows', 'sessao', draft({ text: 'Windows' }));
    writeDictation('linux', 'sessao', voice());
    const result = finishDictation('linux', 'sessao', 'recording-1', { text: 'Retorno tardio', raw: 'Texto original', issue: '' }, active);
    expect(result.draft).toBeNull();
    expect(readDraft('linux', 'sessao')).toEqual(current);
    expect(readDraft('windows', 'sessao')?.text).toBe('Windows');
    expect(readDictation('linux', 'sessao')).toMatchObject({ text: 'Retorno tardio', raw: 'Texto original', status: 'ready', audio });
  });

  it('primeiro transcript associa ditado iniciado sem jsonl', () => {
    writeDraft('linux', 'sessao', draft());
    writeDictation('linux', 'sessao', voice({ transcript: null }));
    expect(finishDictation('linux', 'sessao', 'recording-1', { text: 'Chegou', raw: '', issue: '' }, true).draft?.text)
      .toBe('Mensagem atual Chegou');
  });

  it('primeira associação deixa de ser curinga após recriação com revisão igual', () => {
    writeDraft('linux', 'sessao', draft({ transcript: null }));
    writeDictation('linux', 'sessao', voice({ transcript: null }));
    associateDictationTranscript('linux', 'sessao', '/sessions/original.jsonl');
    expect(readDictation('linux', 'sessao')?.transcript).toBe('/sessions/original.jsonl');
    writeDraft('linux', 'sessao', draft({ transcript: '/sessions/new.jsonl', text: 'Outra época' }));
    associateDictationTranscript('linux', 'sessao', '/sessions/new.jsonl');
    expect(finishDictation('linux', 'sessao', 'recording-1', { text: 'Antiga', raw: '', issue: '' }, true).draft).toBeNull();
    expect(readDraft('linux', 'sessao')?.text).toBe('Outra época');
    expect(readDictation('linux', 'sessao')?.text).toBe('Antiga');
  });

  it('dados inválidos e tokens não passam para a persistência do áudio', () => {
    writeDictation('linux', 'sessao', { ...voice(), token: 'private-token' } as DictationDraft);
    expect(memory.get('draft.v1.dictation:linux::sessao')).not.toContain('private-token');
    expect(() => writeDictation('linux', 'sessao', voice({ draftRevision: -1 }))).toThrow();
    expect(readDictation('linux', 'sessao')?.draftRevision).toBe(3);
  });

  it('resposta de tentativa anterior não substitui a repetição explícita', () => {
    writeDraft('linux', 'sessao', draft());
    writeDictation('linux', 'sessao', voice({ id: 'retry-2' }));
    expect(finishDictation('linux', 'sessao', 'recording-1', { text: 'Antiga', raw: '', issue: '' }, true).draft).toBeNull();
    expect(readDictation('linux', 'sessao')?.id).toBe('retry-2');
    expect(readDraft('linux', 'sessao')?.text).toBe('Mensagem atual');
  });

  it('falha de escrita mantém áudio/resultado recuperável e não altera texto', () => {
    writeDraft('linux', 'sessao', draft());
    writeDictation('linux', 'sessao', voice());
    const set = prefs.set.bind(prefs);
    vi.spyOn(prefs, 'set').mockImplementation((key, value) => {
      if (key === 'draft.v1:linux::sessao') throw new Error('storage unavailable');
      set(key, value);
    });
    expect(() => finishDictation('linux', 'sessao', 'recording-1', { text: 'Guardado', raw: '', issue: '' }, true)).toThrow();
    expect(readDraft('linux', 'sessao')?.text).toBe('Mensagem atual');
    expect(readDictation('linux', 'sessao')).toMatchObject({ text: 'Guardado', status: 'ready', audio });
  });

  it.each([false, true])('falha ao limpar após inserção (recuperação explícita: %s) não permite duplicar ditado', (explicit) => {
    writeDraft('linux', 'sessao', draft());
    writeDictation('linux', 'sessao', voice({ status: explicit ? 'ready' : 'pending', text: explicit ? 'Ditado' : '' }));
    vi.spyOn(prefs, 'remove').mockImplementation(() => { throw new Error('storage unavailable'); });
    const inserted = explicit ? recoverDictation('linux', 'sessao', 'recording-1')
      : finishDictation('linux', 'sessao', 'recording-1', { text: 'Ditado', raw: '', issue: '' }, true);
    expect(inserted.draft?.text).toBe('Mensagem atual Ditado');
    expect(readDictation('linux', 'sessao')?.status).toBe('applied');
    expect(recoverDictation('linux', 'sessao', 'recording-1').draft).toBeNull();
    expect(readDraft('linux', 'sessao')?.text).toBe('Mensagem atual Ditado');
  });

  describe('a sessão muda de nome', () => {
    const spoken = { uri: 'file:///voice-2', name: 'v2.wav', mime: 'audio/wav', kind: 'file' as const, voiceId: '2-b', durationMs: 134_000 };
    const names = () => [...memory.keys()].filter((key) => key.endsWith('::sessao'));

    it('rascunho, ditado, rascunho anterior e áudio à espera vão para o nome novo', () => {
      writeDraft('linux', 'sessao', draft({ attachments: [spoken] }));
      writeRecoverableDraft('linux', 'sessao', draft({ text: 'De antes', transcript: '/sessions/older.jsonl' }));
      writeDictation('linux', 'sessao', voice({ status: 'failed' }));
      savePending([{ id: '3-c', screen: chatScreen('linux', 'sessao'), serverId: 'linux', uri: 'file:///voice-3', name: 'v3.wav', mime: 'audio/wav' }]);
      moveDrafts('linux', 'sessao', 'nova');
      expect(readDraft('linux', 'nova')).toMatchObject({ text: 'Mensagem atual', attachments: [spoken] });
      expect(readRecoverableDraft('linux', 'nova')?.text).toBe('De antes');
      expect(readDictation('linux', 'nova')?.audio).toEqual(audio);
      expect(usePendingDictations.getState().items.map((x) => x.screen)).toEqual([chatScreen('linux', 'nova')]);
      expect(names()).toEqual([]);
      savePending([]);
    });

    it('áudio à espera, sozinho: é achado pela conversa dele, e com texto no nome novo vai para a linha dela, não para o anterior', () => {
      const waiting = { id: '3-c', screen: chatScreen('linux', 'sessao'), serverId: 'linux', uri: 'file:///voice-3', name: 'v3.wav', mime: 'audio/wav', transcript: '/sessions/original.jsonl' };
      const screens = () => usePendingDictations.getState().items.map((x) => x.screen);
      savePending([waiting]);
      expect(adoptRenamedDrafts('linux', 'outra', '/sessions/other.jsonl', null, ['outra'])).toBe(false);
      writeDraft('linux', 'nova', draft({ text: 'Novo' }));
      expect(adoptRenamedDrafts('linux', 'nova', '/sessions/original.jsonl', null, ['nova'])).toBe(true);
      expect(screens()).toEqual([chatScreen('linux', 'nova')]);
      expect(readRecoverableDraft('linux', 'nova')).toBeNull();
      savePending([]);
    });

    it('sem espaço para passar o áudio, nada sai do nome antigo', () => {
      writeDraft('linux', 'sessao', draft());
      savePending([{ id: '3-c', screen: chatScreen('linux', 'sessao'), serverId: 'linux', uri: 'file:///voice-3', name: 'v3.wav', mime: 'audio/wav' }]);
      const write = vi.spyOn(prefs, 'set').mockImplementation(() => { throw new Error('disco cheio'); });
      expect(() => moveDrafts('linux', 'sessao', 'nova')).toThrow();
      write.mockRestore();
      expect(readDraft('linux', 'sessao')?.text).toBe('Mensagem atual');
      expect(usePendingDictations.getState().items.map((x) => x.screen)).toEqual([chatScreen('linux', 'sessao')]);
      savePending([]);
    });

    it('nome que passa a outra sessão: o áudio à espera vai ao rascunho anterior, não à mensagem dela', () => {
      savePending([{ id: '3-c', screen: chatScreen('linux', 'sessao'), serverId: 'linux', uri: 'file:///voice-3', name: 'v3.wav', mime: 'audio/wav' }]);
      retireDraft('linux', 'sessao');
      expect(usePendingDictations.getState().items).toEqual([]);
      expect(readRecoverableDraft('linux', 'sessao')?.attachments).toMatchObject([{ uri: 'file:///voice-3', voiceId: '3-c' }]);
    });

    it('o que já estava no nome novo não é apagado: fica no rascunho anterior dele, com o áudio', () => {
      writeDraft('linux', 'sessao', draft());
      writeDictation('linux', 'nova', voice({ status: 'failed', transcript: '/sessions/other.jsonl', durationMs: 2000 }));
      moveDrafts('linux', 'sessao', 'nova');
      expect(readDraft('linux', 'nova')?.text).toBe('Mensagem atual');
      expect(readDictation('linux', 'nova')).toBeNull();
      expect(readRecoverableDraft('linux', 'nova')?.attachments).toMatchObject([{ uri: audio.uri, voiceId: 'recording-1', durationMs: 2000 }]);
    });

    it('trocado noutro aparelho: a conversa acha pelo transcript o que ficou no nome antigo, sem tocar no de sessão viva', () => {
      writeDraft('linux', 'sessao', draft({ attachments: [spoken] }));
      writeDictation('linux', 'sessao', voice({ status: 'failed' }));
      writeDraft('linux', 'viva', draft({ text: 'De outra' }));
      writeDraft('linux', 'alheia', draft({ text: 'De ninguém', transcript: '/sessions/other.jsonl' }));
      adoptRenamedDrafts('linux', 'nova', '/sessions/original.jsonl', null, ['nova', 'viva']);
      expect(readDraft('linux', 'nova')?.attachments).toEqual([spoken]);
      expect(readDictation('linux', 'nova')?.audio).toEqual(audio);
      expect(names()).toEqual([]);
      expect(readDraft('linux', 'viva')?.text).toBe('De outra');
      expect(readDraft('linux', 'alheia')?.text).toBe('De ninguém');
    });

    it('ditado guardado no nome antigo depois da troca, sem transcript, volta pela vida da sessão', () => {
      const life = `k:${'a'.repeat(32)}`;
      writeDictation('linux', 'sessao', voice({ status: 'failed', transcript: null, life: `${life}:g:1` }));
      adoptRenamedDrafts('linux', 'outra', null, `k:${'b'.repeat(32)}:g:1`, ['outra']);
      expect(readDictation('linux', 'outra')).toBeNull();
      adoptRenamedDrafts('linux', 'nova', null, `${life}:g:2`, ['nova']);
      expect(readDictation('linux', 'nova')?.audio).toEqual(audio);
      expect(names()).toEqual([]);
    });

    it('com texto já escrito no nome novo, o que chega fica no rascunho anterior', () => {
      writeDraft('linux', 'nova', draft({ text: 'Novo' }));
      writeDictation('linux', 'sessao', voice({ status: 'failed' }));
      adoptRenamedDrafts('linux', 'nova', '/sessions/original.jsonl', null, ['nova']);
      expect(readDraft('linux', 'nova')?.text).toBe('Novo');
      expect(readRecoverableDraft('linux', 'nova')?.attachments).toMatchObject([{ uri: audio.uri }]);
      expect(names()).toEqual([]);
    });
  });

  it('limpar ditado não apaga anexo, rascunho nem ditado de outro servidor', () => {
    writeDraft('linux', 'sessao', draft());
    writeDictation('linux', 'sessao', voice());
    writeDictation('windows', 'sessao', voice({ id: 'windows' }));
    clearDictation('linux', 'sessao');
    expect(readDictation('linux', 'sessao')).toBeNull();
    expect(readDictation('windows', 'sessao')?.id).toBe('windows');
    expect(readDraft('linux', 'sessao')?.text).toBe('Mensagem atual');
  });

  it('aceita ditado sem cópia local, só com o caminho do servidor', () => {
    writeDictation('linux', 'sessao', voice({ audio: null, serverPath: 'ditado-1.m4a' }));
    finishDictation('linux', 'sessao', 'recording-1',
      { text: 'Pronto', raw: 'cru', issue: '', serverPath: '/up/sess/ditado-1.m4a', applied: 'prosa' }, false);
    expect(readDictation('linux', 'sessao')).toMatchObject({
      audio: null, serverPath: '/up/sess/ditado-1.m4a', applied: 'prosa', status: 'ready', text: 'Pronto',
    });
  });
});
