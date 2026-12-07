import * as m from '@hangar/core/src/paraglide/messages';

function errorCode(error: unknown): string | undefined {
  if (typeof error === 'object' && error !== null && 'code' in error) {
    const code = (error as { code?: unknown }).code;
    return typeof code === 'string' ? code : undefined;
  }
  return undefined;
}

export function isConnectUnlinkedError(error: unknown): boolean {
  const code = errorCode(error);
  return code === 'connect_not_linked' || code === 'connect_not_running' || code === 'connect_unlinked';
}

export function orgErrorText(error: unknown): string {
  switch (errorCode(error)) {
    case 'erro_org_ja_existe':
      return m.company_error_org_taken();
    case 'erro_org_ultimo_admin':
      return m.company_error_last_admin();
    case 'erro_org_ja_membro':
      return m.company_error_already_member();
    case 'erro_org_convite_vencido':
      return m.company_error_invite_expired();
    default:
      return error instanceof Error && error.message ? error.message : m.native_invalid_response();
  }
}

export function formatMemberLabel(account: string, displayName: string | null | undefined): string {
  const clean = displayName?.trim();
  return clean ? `${clean} (@${account})` : `@${account}`;
}

export function suggestSlugFromName(name: string): string {
  let out = '';
  let prevDash = false;
  for (const ch of name.trim().toLowerCase()) {
    if ((ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9')) {
      out += ch;
      prevDash = false;
    } else if (out.length > 0 && !prevDash) {
      out += '-';
      prevDash = true;
    }
    if (out.length >= 32) break;
  }
  return out.replace(/^-+|-+$/g, '');
}
