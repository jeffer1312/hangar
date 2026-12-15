import type { VaultRequest, VaultUseKind } from '@hangar/core';
import type { IconName } from '../../ui/Icon';
import * as m from '@hangar/core/src/paraglide/messages';

const USE_LABEL: Record<VaultUseKind, () => string> = {
  fill: m.vault_app_use_fill,
  exec: m.vault_app_use_exec,
  file: m.vault_app_use_file,
};

/** Separa `servidor::sessao` para destacar sessão e máquina na interface. */
export function parseVaultOrigin(origin: string): { machine: string; session: string } {
  const idx = origin.indexOf('::');
  if (idx <= 0) return { machine: '', session: origin };
  return { machine: origin.slice(0, idx), session: origin.slice(idx + 2) };
}

/** Segundos até o pedido expirar; `null` quando o servidor não informou um prazo válido. */
export function vaultSecondsLeft(expiresAt: number | undefined, nowMs: number): number | null {
  if (typeof expiresAt !== 'number' || !Number.isFinite(expiresAt) || expiresAt <= 0) return null;
  return Math.max(0, Math.ceil(expiresAt - nowMs / 1000));
}

/** Ícone do mini-selo no canto do emblema: identifica de relance o tipo do pedido. */
export function vaultSubIcon(request: Pick<VaultRequest, 'kind' | 'use'>): IconName {
  if (request.kind === 'entry') return 'Plus';
  if (request.use === 'exec') return 'Terminal';
  if (request.use === 'fill') return 'Globe';
  return 'FileText';
}

export function vaultUseLabel(use: VaultUseKind | string | undefined): string {
  if (!use) return '';
  return USE_LABEL[use as VaultUseKind]?.() ?? use;
}

/** Prévia de uma linha no cartão fechado (chat e lista com 1 pedido). */
export function vaultPreviewSubtitle(request: Pick<VaultRequest, 'kind' | 'use' | 'target' | 'reason'>): { text: string; mono: boolean } {
  if (request.kind === 'entry') {
    return { text: m.vault_app_notice_entry_hint(), mono: false };
  }
  if (request.use === 'exec' && request.target) {
    return { text: `$ ${request.target}`, mono: true };
  }
  if (request.use === 'fill' && request.target) {
    return { text: m.vault_app_notice_login_in({ target: request.target }), mono: false };
  }
  if (request.use === 'file') {
    return { text: m.vault_app_use_file(), mono: false };
  }
  return { text: request.reason || m.vault_app_requests_open(), mono: false };
}

/** Prazo mais curto dentre os pedidos abertos de uma máquina (para o aviso na lista). */
export function earliestExpiry(requests: readonly Pick<VaultRequest, 'expires_at'>[]): number | undefined {
  let min: number | undefined;
  for (const r of requests) {
    if (typeof r.expires_at === 'number' && Number.isFinite(r.expires_at) && r.expires_at > 0) {
      min = min === undefined ? r.expires_at : Math.min(min, r.expires_at);
    }
  }
  return min;
}
