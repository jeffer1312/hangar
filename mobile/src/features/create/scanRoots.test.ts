import { expect, it } from 'vitest';
import { addScanRoot, parseScanRoots } from './scanRoots';

it('lê a string "a,b" do servidor aparando, sem vazios nem repetidos', () => {
  expect(parseScanRoots(' ~/pessoal , ,~/sistemas,~/pessoal ')).toEqual(['~/pessoal', '~/sistemas']);
  expect(parseScanRoots('')).toEqual([]);
});

it('valor que não é texto (campo ausente ou nulo) vira lista vazia', () => {
  expect(parseScanRoots(null)).toEqual([]);
  expect(parseScanRoots(undefined)).toEqual([]);
  expect(parseScanRoots(3)).toEqual([]);
});

it('acrescenta o caminho no fim e devolve a string a gravar', () => {
  expect(addScanRoot('~/pessoal, ~/sistemas', '/srv/projetos')).toBe('~/pessoal,~/sistemas,/srv/projetos');
});

it('lista vazia recebe o primeiro caminho', () => {
  expect(addScanRoot('', '/srv')).toBe('/srv');
});

it('caminho já presente não monta pedido, mesmo com barra no fim ou espaços', () => {
  expect(addScanRoot('/a,/srv/projetos', '/srv/projetos')).toBeNull();
  expect(addScanRoot('/a, /srv/projetos/ ', '/srv/projetos')).toBeNull();
  expect(addScanRoot('/a,C:\\dev\\', 'c:\\dev')).toBeNull();
});

it('a raiz do sistema não perde a barra ao comparar', () => {
  expect(addScanRoot('/a', '/')).toBe('/a,/');
  expect(addScanRoot('/', '/')).toBeNull();
});

it('sem nada gravado, a pasta nova entra junto das raízes que o servidor usa hoje', () => {
  const effective = ['/home/eu/pessoal', '/home/eu/sistemas'];
  expect(addScanRoot('', '/srv', effective)).toBe('/home/eu/pessoal,/home/eu/sistemas,/srv');
  expect(addScanRoot(undefined, '/home/eu/sistemas/', effective)).toBeNull();
  // O gravado vence a lista efetiva.
  expect(addScanRoot('~/a', '/srv', effective)).toBe('~/a,/srv');
});
