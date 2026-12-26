import { describe, expect, it } from 'vitest';
import {
  measuredDaysAgo, sortTranscriptionModels, splitTranscriptionModels, type TranscriptionModel,
} from './transcriptionModels';

const model = (id: string, ms: number | null, price: number | null, suggested = true): TranscriptionModel => ({
  id, name: id, suggested, price_per_hour: price, measured: ms === null ? null : { ms, at: 1 },
});
const ids = (list: TranscriptionModel[]) => list.map((x) => x.id);

describe('modelos de transcrição', () => {
  const list = [model('a', null, 0.2), model('b', 1200, null), model('c', 900, 0.2), model('d', 1200, 0), model('e', null, null)];

  it('mais rápido: por tempo, sem medida no fim, empate na ordem do servidor', () => {
    expect(ids(sortTranscriptionModels(list, 'fastest'))).toEqual(['c', 'b', 'd', 'a', 'e']);
  });

  it('mais barato: grátis primeiro e sem preço no fim', () => {
    expect(ids(sortTranscriptionModels(list, 'cheapest'))).toEqual(['d', 'a', 'c', 'b', 'e']);
  });

  it('à vista e medidos: sugeridos e o em uso, mesmo fora do catálogo', () => {
    const catalog = [model('x', null, null), model('y', null, null, false), model('z', null, null, false)];
    const used = splitTranscriptionModels(catalog, 'z');
    expect([ids(used.main), ids(used.others)]).toEqual([['x', 'z'], ['y']]);
    const typed = splitTranscriptionModels(catalog, 'digitado');
    expect([ids(typed.main), ids(typed.others)]).toEqual([['x', 'digitado'], ['y', 'z']]);
  });

  it('conta o dia do calendário, não 24 horas', () => {
    const now = new Date(2026, 11, 26, 0, 10).getTime();
    expect(measuredDaysAgo(new Date(2026, 11, 26, 0, 5).getTime() / 1000, now)).toBe(0);
    expect(measuredDaysAgo(new Date(2026, 11, 25, 23, 50).getTime() / 1000, now)).toBe(1);
    expect(measuredDaysAgo(new Date(2026, 11, 20, 12, 0).getTime() / 1000, now)).toBe(6);
  });
});
