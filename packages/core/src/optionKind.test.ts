import { describe, test, expect } from 'vitest';
import { kindOf, isPermission } from './optionKind';

describe('optionKind', () => {
  test('permission en com always', () => {
    expect(isPermission(['Yes', "Yes, and don't ask again", 'No'])).toBe(true);
    expect(kindOf("Yes, and don't ask again")).toBe('always');
  });
  test('permission pt Sim/Não', () => {
    expect(isPermission(['Sim', 'Não'])).toBe(true);
    expect(kindOf('Sim')).toBe('allow');
    expect(kindOf('Não')).toBe('deny');
  });
  test('permission pt Antigravity sem terminal (Permitir / Negar / Negar sempre / Cancelar)', () => {
    const opts = ['Permitir uma vez', 'Permitir nesta conversa (executar comandos)', 'Negar', 'Negar sempre', 'Cancelar'];
    expect(isPermission(opts)).toBe(true);
    expect(kindOf(opts[0])).toBe('allow');
    expect(kindOf(opts[1])).toBe('always');
    expect(kindOf(opts[2])).toBe('deny');
    expect(kindOf(opts[3])).toBe('deny');
    expect(kindOf(opts[4])).toBe('other');
    expect(kindOf('Não perguntar novamente')).toBe('always');
  });
  test('permission en Antigravity TUI e Allow/Deny', () => {
    expect(isPermission([
      'Yes, run command',
      'Yes, and always allow in this conversation for commands',
      'Yes, and always allow for commands (Persist to settings.json)',
      'No, cancel',
    ])).toBe(true);
    expect(isPermission(['Allow once', 'Allow always', 'Deny'])).toBe(true);
    expect(kindOf('Allow once')).toBe('allow');
    expect(kindOf('Allow always')).toBe('always');
    expect(kindOf('Deny')).toBe('deny');
  });
  test('não permission genérica', () => {
    expect(isPermission(['opção A', 'opção B'])).toBe(false);
    expect(kindOf('opção A')).toBe('other');
  });
});
