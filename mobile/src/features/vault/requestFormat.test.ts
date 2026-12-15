import { describe, expect, it } from 'vitest';
import { earliestExpiry, parseVaultOrigin, vaultPreviewSubtitle, vaultSecondsLeft, vaultSubIcon } from './requestFormat';
import * as m from '@hangar/core/src/paraglide/messages';

describe('requestFormat', () => {
  it('separa máquina e sessão de servidor::sessao', () => {
    expect(parseVaultOrigin('notebook::site-novo')).toEqual({ machine: 'notebook', session: 'site-novo' });
    expect(parseVaultOrigin('so-sessao')).toEqual({ machine: '', session: 'so-sessao' });
  });

  it('calcula segundos restantes sem estourar abaixo de zero', () => {
    expect(vaultSecondsLeft(1000, 955_000)).toBe(45);
    expect(vaultSecondsLeft(1000, 1_005_000)).toBe(0);
    expect(vaultSecondsLeft(0, 1_000_000)).toBeNull();
    expect(vaultSecondsLeft(undefined, 1_000_000)).toBeNull();
  });

  it('escolhe o menor prazo válido da fila', () => {
    expect(earliestExpiry([{ expires_at: 300 }, { expires_at: 120 }, { expires_at: 0 }])).toBe(120);
    expect(earliestExpiry([{ expires_at: 0 }])).toBeUndefined();
  });

  it('mapeia ícone do mini-selo e prévia por tipo de pedido', () => {
    expect(vaultSubIcon({ kind: 'entry' })).toBe('Plus');
    expect(vaultSubIcon({ kind: 'approve', use: 'exec' })).toBe('Terminal');
    expect(vaultSubIcon({ kind: 'approve', use: 'fill' })).toBe('Globe');
    expect(vaultSubIcon({ kind: 'approve', use: 'file' })).toBe('FileText');

    expect(vaultPreviewSubtitle({ kind: 'approve', use: 'exec', target: 'wrangler deploy', reason: '' })).toEqual({
      text: '$ wrangler deploy',
      mono: true,
    });
    expect(vaultPreviewSubtitle({ kind: 'approve', use: 'fill', target: 'github.com', reason: '' })).toEqual({
      text: m.vault_app_notice_login_in({ target: 'github.com' }),
      mono: false,
    });
    expect(vaultPreviewSubtitle({ kind: 'entry', reason: 'motivo' })).toEqual({
      text: m.vault_app_notice_entry_hint(),
      mono: false,
    });
  });
});
