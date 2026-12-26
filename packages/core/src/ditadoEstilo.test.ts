import { describe, it, expect } from 'vitest';
import { dictationLimitOptions, dictationOrganizationOf } from './ditadoEstilo';

describe('dictationOrganizationOf', () => {
  it('lê o modo como o Rust: só harness e external_api organizam', () => {
    expect(dictationOrganizationOf({ dictation_organization_mode: { valor: 'harness' } })).toBe('on');
    expect(dictationOrganizationOf({ dictation_organization_mode: { valor: 'external_api' } })).toBe('on');
    expect(dictationOrganizationOf({ dictation_organization_mode: { valor: 'none' } })).toBe('off');
    expect(dictationOrganizationOf({ dictation_organization_mode: { valor: '' } })).toBe('off');
  });

  it('servidor sem o campo mantém o seletor', () => {
    expect(dictationOrganizationOf({})).toBe('unknown');
    expect(dictationOrganizationOf(undefined)).toBe('unknown');
    expect(dictationOrganizationOf({ dictation_organization_mode: { valor: 'modo_futuro' } })).toBe('unknown');
  });
});

describe('dictationLimitOptions', () => {
  it('não oferece tempo menor ou igual ao já gravado', () => {
    expect(dictationLimitOptions(0)).toEqual([5, 10, 15, 20, 30]);
    expect(dictationLimitOptions(299_999)).toEqual([5, 10, 15, 20, 30]);
    expect(dictationLimitOptions(300_000)).toEqual([10, 15, 20, 30]);
    expect(dictationLimitOptions(1_800_000)).toEqual([]);
  });
});
