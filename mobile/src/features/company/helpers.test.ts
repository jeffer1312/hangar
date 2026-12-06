import { describe, expect, it } from 'vitest';
import { formatMemberLabel, isConnectUnlinkedError, suggestSlugFromName } from './helpers';

function codedError(code: string, message = code): Error & { code: string } {
  return Object.assign(new Error(message), { code });
}

describe('company helpers', () => {
  it('identifies connect unlinked errors', () => {
    expect(isConnectUnlinkedError(codedError('connect_not_linked'))).toBe(true);
    expect(isConnectUnlinkedError(codedError('connect_not_running'))).toBe(true);
    expect(isConnectUnlinkedError(codedError('erro_org_ja_existe'))).toBe(false);
    expect(isConnectUnlinkedError(new Error('network'))).toBe(false);
  });

  it('formats member labels with optional display name', () => {
    expect(formatMemberLabel('waldir', 'Waldir Jr.')).toBe('Waldir Jr. (@waldir)');
    expect(formatMemberLabel('jefferson', '   ')).toBe('@jefferson');
    expect(formatMemberLabel('jefferson', null)).toBe('@jefferson');
  });

  it('suggests valid lowercase slug from name', () => {
    expect(suggestSlugFromName('Promedico Dev')).toBe('promedico-dev');
    expect(suggestSlugFromName('  Acme--2026  ')).toBe('acme-2026');
    expect(suggestSlugFromName('---')).toBe('');
  });
});
