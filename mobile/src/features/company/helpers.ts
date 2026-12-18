import { ORG_AVATAR_MAX_BYTES, type OrgAvatarType, type OrgJoinInvite } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { fromBase64 } from '../../ui/base64';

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

/** Códigos em que o servidor recusa convites por falta de vínculo ou autorização da máquina no Connect:
 *  espelha o nativo (`pauses_connect_poll`) e espaça o poll automático para 10 min. */
export function pausesConnectInvitesPoll(error: unknown): boolean {
  const code = errorCode(error);
  return (
    code === 'connect_not_linked' ||
    code === 'connect_unlinked' ||
    code === 'connect_account_machine_unknown' ||
    code === 'connect_account_machine_revoked' ||
    code === 'connect_account_machine_pending'
  );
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

export const JOIN_INVITE_DEFAULT = { max_uses: 20, ttl_days: 7 } as const;
// O Connect antigo recusa os dois em 0 (422); o erro aparece, sem virar um convite comum.
export const JOIN_INVITE_PERMANENT = { max_uses: 0, ttl_days: 0 } as const;

// max_uses 0 é o código permanente; o expires_at dele (ano 9999) não é mostrado.
export function joinInviteUsageText(inv: Pick<OrgJoinInvite, 'uses' | 'max_uses'>): string {
  return inv.max_uses > 0
    ? m.company_invite_uses({ used: String(inv.uses), max: String(inv.max_uses) })
    : m.company_invite_permanent({ used: String(inv.uses) });
}

export function formatMemberLabel(account: string, displayName: string | null | undefined): string {
  const clean = displayName?.trim();
  return clean ? `${clean} (@${account})` : `@${account}`;
}

/** Recusa do envio da foto: 413 e 422 têm frase própria, mesmo sem código no corpo (o mesmo do nativo). */
export function orgAvatarErrorText(error: unknown): string {
  const status = typeof error === 'object' && error !== null ? (error as { status?: unknown }).status : undefined;
  if (status === 413) return m.company_photo_too_big();
  if (status === 422) return m.company_photo_bad_type();
  return orgErrorText(error);
}

export type OrgAvatarPayload = { contentType: OrgAvatarType; dataBase64: string };

/** O tipo pelos primeiros bytes, só entre os três que o Connect guarda (a regra do nativo, `raster_type`). */
export function orgAvatarTypeFromBytes(head: readonly number[]): OrgAvatarType | null {
  const at = (i: number, ...bytes: number[]) => bytes.every((b, k) => head[i + k] === b);
  if (at(0, 0x89, 0x50, 0x4e, 0x47)) return 'image/png';
  if (at(0, 0xff, 0xd8, 0xff)) return 'image/jpeg';
  if (at(0, 0x52, 0x49, 0x46, 0x46) && at(8, 0x57, 0x45, 0x42, 0x50)) return 'image/webp';
  return null;
}

/** A miniatura lida do disco pronta para `uploadOrgAvatar`: base64 sem `data:`, tipo pelos bytes (o cache do
 *  expo-image escolhe o formato) e recusa acima de 128 KiB antes de mandar. */
export function orgAvatarPayload(base64: string): OrgAvatarPayload | 'too_big' | 'unreadable' {
  const data = base64.replace(/^data:[^,]*,/, '').replace(/\s+/g, '');
  // Os 16 primeiros caracteres (12 bytes) bastam para reconhecer o tipo.
  const contentType = orgAvatarTypeFromBytes(Array.from(fromBase64(data.slice(0, 16))));
  if (!contentType) return 'unreadable';
  const padding = data.endsWith('==') ? 2 : data.endsWith('=') ? 1 : 0;
  if (Math.floor((data.length * 3) / 4) - padding > ORG_AVATAR_MAX_BYTES) return 'too_big';
  return { contentType, dataBase64: data };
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
