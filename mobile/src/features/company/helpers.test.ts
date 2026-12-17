import { describe, expect, it } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import {
  formatMemberLabel,
  isConnectUnlinkedError,
  JOIN_INVITE_DEFAULT,
  JOIN_INVITE_PERMANENT,
  joinInviteUsageText,
  orgAvatarErrorText,
  orgAvatarPayload,
  orgAvatarTypeFromBytes,
  pausesConnectInvitesPoll,
  suggestSlugFromName,
} from './helpers';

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

  it('pauses invites polling when Connect is unlinked or refuses the machine, but not while starting', () => {
    for (const code of [
      'connect_not_linked',
      'connect_unlinked',
      'connect_account_machine_unknown',
      'connect_account_machine_revoked',
      'connect_account_machine_pending',
    ]) {
      expect(pausesConnectInvitesPoll(codedError(code))).toBe(true);
    }
    expect(pausesConnectInvitesPoll(codedError('connect_not_running'))).toBe(false);
    expect(pausesConnectInvitesPoll(codedError('connect_service_unreachable'))).toBe(false);
    expect(pausesConnectInvitesPoll(new Error('network'))).toBe(false);
  });

  it('formats member labels with optional display name', () => {
    expect(formatMemberLabel('waldir', 'Waldir Jr.')).toBe('Waldir Jr. (@waldir)');
    expect(formatMemberLabel('jefferson', '   ')).toBe('@jefferson');
    expect(formatMemberLabel('jefferson', null)).toBe('@jefferson');
  });

  it('asks the permanent code with zero uses and zero days, the regular invite stays 20 uses and 7 days', () => {
    expect(JOIN_INVITE_PERMANENT).toEqual({ max_uses: 0, ttl_days: 0 });
    expect(JOIN_INVITE_DEFAULT).toEqual({ max_uses: 20, ttl_days: 7 });
  });

  it('shows the permanent code as no limit and no expiry, never the year 9999 date', () => {
    const permanent = { uses: 3, max_uses: 0, expires_at: 253402300799 };
    const text = joinInviteUsageText(permanent);
    expect(text).toBe(m.company_invite_permanent({ used: '3' }));
    expect(text).not.toContain('9999');
    expect(joinInviteUsageText({ uses: 2, max_uses: 20 })).toBe(m.company_invite_uses({ used: '2', max: '20' }));
  });

  const PNG = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
  const JPEG = [0xff, 0xd8, 0xff, 0xe0];
  const WEBP = [0x52, 0x49, 0x46, 0x46, 1, 2, 3, 4, 0x57, 0x45, 0x42, 0x50];
  const HEIC = [0, 0, 0, 0x18, 0x66, 0x74, 0x79, 0x70, 0x68, 0x65, 0x69, 0x63];
  const b64 = (head: number[], total = head.length) => {
    const bytes = new Uint8Array(total);
    bytes.set(head);
    return Buffer.from(bytes).toString('base64');
  };

  it('photo type comes from the bytes, only PNG, JPEG and WebP', () => {
    expect(orgAvatarTypeFromBytes(PNG)).toBe('image/png');
    expect(orgAvatarTypeFromBytes(JPEG)).toBe('image/jpeg');
    expect(orgAvatarTypeFromBytes(WEBP)).toBe('image/webp');
    expect(orgAvatarTypeFromBytes(HEIC)).toBeNull();
    expect(orgAvatarTypeFromBytes([])).toBeNull();
  });

  it('photo payload is bare base64 with the sniffed type, whatever prefix the reader left', () => {
    const data = b64(JPEG, 300);
    expect(orgAvatarPayload(data)).toEqual({ contentType: 'image/jpeg', dataBase64: data });
    expect(orgAvatarPayload(`data:image/png;base64,${b64(WEBP, 40)}`)).toEqual({ contentType: 'image/webp', dataBase64: b64(WEBP, 40) });
    expect(orgAvatarPayload(`${data.slice(0, 20)}\n${data.slice(20)}`)).toEqual({ contentType: 'image/jpeg', dataBase64: data });
  });

  it('photo above 128 KiB is refused in the app, exactly 128 KiB goes', () => {
    expect(orgAvatarPayload(b64(PNG, 128 * 1024))).toEqual({ contentType: 'image/png', dataBase64: b64(PNG, 128 * 1024) });
    expect(orgAvatarPayload(b64(PNG, 128 * 1024 + 1))).toBe('too_big');
  });

  it('photo in another format or empty is unreadable, never sent with a guessed type', () => {
    expect(orgAvatarPayload(b64(HEIC, 100))).toBe('unreadable');
    expect(orgAvatarPayload('')).toBe('unreadable');
  });

  it('photo refusal from the server: 413 and 422 have their own text, the rest is the usual org text', () => {
    const refused = (status: number) => Object.assign(new Error(`${status}: x`), { status });
    expect(orgAvatarErrorText(refused(413))).toBe(m.company_photo_too_big());
    expect(orgAvatarErrorText(refused(422))).toBe(m.company_photo_bad_type());
    expect(orgAvatarErrorText(Object.assign(new Error('x'), { code: 'erro_org_ja_membro' }))).toBe(m.company_error_already_member());
  });

  it('suggests valid lowercase slug from name', () => {
    expect(suggestSlugFromName('Promedico Dev')).toBe('promedico-dev');
    expect(suggestSlugFromName('  Acme--2026  ')).toBe('acme-2026');
    expect(suggestSlugFromName('---')).toBe('');
  });
});
