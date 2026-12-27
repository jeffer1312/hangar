import { describe, expect, it } from 'vitest';
import {
  matchRange,
  expandMentionsForLegacyServer,
  filterSessionMentions,
  insertSessionMention,
  mentionQueryAt,
  reconcileSessionMentions,
  removeSessionMention,
  splitMentionSegments,
  type SessionMentionCandidate,
} from './sessionMentions';

const cand = (over: Partial<SessionMentionCandidate> & { name: string; target: string }): SessionMentionCandidate => ({
  machine: null,
  machineLabel: 'Notebook',
  serverId: 'srv-1',
  state: 'idle',
  description: '',
  lastActivity: 100,
  ...over,
});

describe('sessionMentions', () => {
  it('acha o trecho digitado no nome, sem ligar para acento e maiúscula', () => {
    const name = 'Correção-voz';
    const range = matchRange(name, 'correcao')!;
    expect(name.slice(...range)).toBe('Correção');
    expect(matchRange(name, 'notebook')).toBeNull();
    expect(matchRange(name, ' ')).toBeNull();
    expect(matchRange('Correção'.normalize('NFD'), 'cao')).toBeNull();
  });

  it('detecta @ sob o cursor e ignora e-mails', () => {
    expect(mentionQueryAt('@', 1)).toEqual({ start: 0, end: 1, query: '' });
    expect(mentionQueryAt('manda pra @han', 14)).toEqual({ start: 10, end: 14, query: 'han' });
    expect(mentionQueryAt('veja (@api', 10)).toEqual({ start: 6, end: 10, query: 'api' });
    expect(mentionQueryAt('@src/foo(bar', 12)).toEqual({ start: 0, end: 12, query: 'src/foo(bar' });
    expect(mentionQueryAt('contato eu@empresa.com', 22)).toBeNull();
  });

  it('marca nomes repetidos entre máquinas e qualifica o token inserido', () => {
    const list = filterSessionMentions([
      cand({ name: 'hangar', target: 'hangar', machine: 'notebook-jefferson', machineLabel: 'Notebook', lastActivity: 200 }),
      cand({ name: 'hangar', target: 'delphi-02::hangar', machine: 'delphi-02', machineLabel: 'Delphi 02', serverId: 'srv-2', lastActivity: 150 }),
      cand({ name: 'site', target: 'tardis::site', machine: 'tardis', machineLabel: 'Tardis', serverId: 'srv-3', lastActivity: 100 }),
    ], '');
    expect(list.map((x) => [x.target, x.ambiguous])).toEqual([
      ['hangar', true],
      ['delphi-02::hangar', true],
      ['tardis::site', false],
    ]);
    const first = insertSessionMention('manda pra @han', { start: 10, end: 14 }, list[1], []);
    expect(first.text).toBe('manda pra @hangar (Delphi 02) ');
    expect(first.mentions).toHaveLength(1);
    expect(first.mentions[0].target).toBe('delphi-02::hangar');

    const unique = insertSessionMention('avisa @si', { start: 6, end: 9 }, list[2], []);
    expect(unique.text).toBe('avisa @site ');
    expect(unique.mentions[0].target).toBe('tardis::site');
  });

  it('reconcilia, remove e expande para servidor antigo sem ambiguidade', () => {
    const m = { token: '@site', target: 'tardis::site', name: 'site', machine: 'tardis', machine_label: 'Tardis' };
    const amb = { token: '@hangar (Delphi 02)', target: 'delphi-02::hangar', name: 'hangar', machine: 'delphi-02', machine_label: 'Delphi 02' };
    expect(reconcileSessionMentions('avisa @site agora', [m])).toEqual([m]);
    expect(reconcileSessionMentions('avisa agora', [m])).toEqual([]);
    expect(removeSessionMention('avisa @site agora', [m], 'tardis::site')).toEqual({ text: 'avisa agora', mentions: [] });
    expect(removeSessionMention('manda pra @hangar (Delphi 02) revisar', [amb], 'delphi-02::hangar')).toEqual({ text: 'manda pra revisar', mentions: [] });
    expect(expandMentionsForLegacyServer('avisa @site agora', [m])).toBe('avisa @tardis::site agora');
    expect(expandMentionsForLegacyServer('manda pra @hangar (Delphi 02) revisar', [amb])).toBe('manda pra @delphi-02::hangar revisar');
    expect(splitMentionSegments('avisa @site agora', [m])).toEqual([
      { kind: 'text', text: 'avisa ' },
      { kind: 'mention', mention: m },
      { kind: 'text', text: ' agora' },
    ]);
    expect(splitMentionSegments('manda pra @hangar (Delphi 02) revisar', [amb])).toEqual([
      { kind: 'text', text: 'manda pra ' },
      { kind: 'mention', mention: amb },
      { kind: 'text', text: ' revisar' },
    ]);
  });

  it('reutiliza token existente, respeita limite, corta rótulo longo e protege prefixos/cascatas', () => {
    const api = { token: '@api', target: 'delphi::api', name: 'api', machine: 'delphi', machine_label: 'Delphi' };
    const apiV2 = { token: '@api.v2', target: 'api.v2', name: 'api.v2', machine: 'local', machine_label: 'Local' };
    const dev = { token: '@dev', target: 'other::dev', name: 'dev', machine: 'other', machine_label: 'Other' };
    const apiDev = { token: '@api', target: 'dev::api', name: 'api', machine: 'dev', machine_label: 'Dev' };

    // T17: reutiliza token já registrado para o mesmo target mesmo quando agora é ambíguo
    const again = insertSessionMention(
      '@api e @ap',
      { start: 7, end: 10 },
      { ...cand({ name: 'api', target: 'delphi::api', machine: 'delphi', machineLabel: 'Delphi' }), ambiguous: true },
      [api],
    );
    expect(again.text).toBe('@api e @api ');
    expect(again.mention?.token).toBe('@api');

    // T18: limite verificado antes de alterar o texto
    const capped = insertSessionMention(
      '@api @nova',
      { start: 5, end: 10 },
      { ...cand({ name: 'nova', target: 'nova' }), ambiguous: false },
      [api],
      1,
    );
    expect(capped.limited).toBe(true);
    expect(capped.text).toBe('@api @nova');
    expect(capped.mentions).toEqual([api]);

    // T1: machine_label acima de 128 caracteres é cortado no cliente
    const longLabel = 'M'.repeat(200);
    const withLong = insertSessionMention(
      '@x',
      { start: 0, end: 2 },
      { ...cand({ name: 'x', target: 'x', machineLabel: longLabel }), ambiguous: true },
      [],
    );
    expect(withLong.mention?.machine_label?.length).toBe(128);

    // T19: reconciliação exige token completo, não substring
    expect(reconcileSessionMentions('@api-v2', [api])).toEqual([]);
    expect(reconcileSessionMentions('@api.v2', [api])).toEqual([]);
    expect(reconcileSessionMentions('veja @api.', [api])).toEqual([api]);
    expect(reconcileSessionMentions('veja @api, agora', [api])).toEqual([api]);

    // T20: remoção preserva tokens maiores com ponto
    expect(removeSessionMention('@api e @api.v2', [api, apiV2], 'delphi::api')).toEqual({
      text: 'e @api.v2',
      mentions: [apiV2],
    });

    // T21: expansão em passagem única sem prefixo nem cascata
    expect(expandMentionsForLegacyServer('@api e @api.v2', [api, apiV2])).toBe('@delphi::api e @api.v2');
    expect(expandMentionsForLegacyServer('@api', [apiDev, dev])).toBe('@dev::api');
  });
});
