import { expect, it } from 'vitest';
import { joinList } from '@hangar/core';
import { fitNodes, MAX_NODES, sidePlaces } from '../mainMachine/Stage';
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

it('o palco corta as que não cabem sem perder a escolhida nem a ordem', () => {
  const many = Array.from({ length: MAX_NODES + 3 }, (_, index) => index);
  const last = many[many.length - 1];
  expect(fitNodes(many.slice(0, MAX_NODES), undefined)).toEqual(many.slice(0, MAX_NODES));
  expect(fitNodes(many, last)).toEqual([...many.slice(0, MAX_NODES - 1), last]);
  expect(fitNodes(many, 2)).toEqual(many.slice(0, MAX_NODES));
});

it('uma só fica de frente para a do meio; duas, uma de cada lado dela', () => {
  const one = sidePlaces(1, 100, 10);
  expect(one.spots[0].x).toBeLessThan(one.hub.x);
  expect(sidePlaces(1, 100, 10, true).spots[0].x).toBeGreaterThan(sidePlaces(1, 100, 10, true).hub.x);
  const two = sidePlaces(2, 100, 10);
  expect(two.spots[0].x).toBeLessThan(two.hub.x);
  expect(two.spots[1].x).toBeGreaterThan(two.hub.x);
});
