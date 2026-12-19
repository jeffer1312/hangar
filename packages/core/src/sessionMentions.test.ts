import { describe, expect, it } from 'vitest';
import {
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
  it('detecta @ sob o cursor e ignora e-mails', () => {
    expect(mentionQueryAt('@', 1)).toEqual({ start: 0, end: 1, query: '' });
    expect(mentionQueryAt('manda pra @han', 14)).toEqual({ start: 10, end: 14, query: 'han' });
    expect(mentionQueryAt('veja (@api', 10)).toEqual({ start: 6, end: 10, query: 'api' });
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
});
