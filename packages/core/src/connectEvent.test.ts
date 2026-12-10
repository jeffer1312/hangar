import { describe, expect, test } from 'vitest';
import { parseConnectEvent } from './connectEvent';

describe('parseConnectEvent', () => {
  test('host conferido de fora', () => {
    expect(parseConnectEvent('{"host":"pc1.acme.hangar.dev.br"}')).toEqual({ host: 'pc1.acme.hangar.dev.br' });
  });

  test('host nulo: Connect desligado ou túnel caído', () => {
    expect(parseConnectEvent('{"host":null}')).toEqual({ host: null });
  });

  test.each([
    ['JSON torto', '{"host":'],
    ['sem o campo', '{}'],
    ['host vazio', '{"host":""}'],
    ['host que não é texto', '{"host":42}'],
    ['host com esquema', '{"host":"https://pc1.acme.hangar.dev.br"}'],
    ['lista no lugar do objeto', '[]'],
    ['nulo no lugar do objeto', 'null'],
  ])('%s fica de fora', (_case, data) => {
    expect(parseConnectEvent(data)).toBeNull();
  });
});
