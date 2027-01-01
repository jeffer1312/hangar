import { expect, it } from 'vitest';
import { joinList } from '@hangar/core';
import { pathStops, stageSides, stopPlace, type StageStop } from './ChoiceStage';

const stop = (id: string): StageStop => ({ id, name: id, icon: 'Laptop' });
const all = ['casa', 'notebook', 'vm'].map(stop);

it('até duas máquinas, cada uma tem o lado dela', () => {
  expect(stageSides(all.slice(0, 2), 'notebook', null).map(({ id }) => id)).toEqual(['casa', 'notebook']);
});

it('com mais de duas, a atual fica de um lado e as outras se juntam no outro', () => {
  const [home, others] = stageSides(all, 'notebook', null);
  expect(home.id).toBe('notebook');
  expect(others.name).toBe(joinList(['casa', 'vm']));
});

it('a tocada toma o lugar das juntas', () => {
  expect(stageSides(all, 'notebook', 'vm').map(({ id }) => id)).toEqual(['notebook', 'vm']);
});

const machine = { name: 'gyn', icon: 'Laptop' } as const;
const crumbs = ['casa', 'projetos', 'hangar', 'mobile'].map((label, index, labels) => ({ label, path: `/${labels.slice(0, index + 1).join('/')}`, git: label === 'hangar' }));

it('o caminho vai da máquina à pasta aberta, e só as de trás voltam', () => {
  const stops = pathStops(machine, crumbs.slice(0, 3));
  expect(stops.map(({ name }) => name)).toEqual(['gyn', 'casa', 'projetos', 'hangar']);
  expect(stops.map(({ back }) => back?.path)).toEqual([undefined, '/casa', '/casa/projetos', undefined]);
  expect(stops[3].icon).toBe('GitBranch');
});

it('caminho fundo fica em quatro quadrados, e o "…" volta à pasta de cima', () => {
  const stops = pathStops(machine, crumbs);
  expect(stops).toHaveLength(4);
  expect([stops[0].name, stops[1].name, stops[3].name]).toEqual(['gyn', 'casa', 'mobile']);
  expect(stops[2]).toMatchObject({ icon: 'Ellipsis', back: { name: 'hangar', path: '/casa/projetos/hangar' } });
});

it('o nome do quadrado não passa da borda nem encosta no do vizinho', () => {
  for (const count of [1, 2, 3, 4]) {
    const places = Array.from({ length: count }, (_, index) => stopPlace(count, index));
    for (const [index, { at, room }] of places.entries()) {
      expect(at - room / 2).toBeGreaterThanOrEqual(-1e-9);
      expect(at + room / 2).toBeLessThanOrEqual(1 + 1e-9);
      if (index) expect(places[index - 1].at + places[index - 1].room / 2).toBeLessThanOrEqual(at - room / 2 + 1e-9);
    }
  }
});
