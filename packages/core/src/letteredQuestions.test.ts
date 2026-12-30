import { describe, expect, it } from 'vitest';
import fixtures from './letteredQuestions.fixtures.json';
import { composeLettered, hasMarkdownDefinitions, letteredComplete, letteredCuts, letteredPresentation, pickLettered, splitRecommendation, toggleLettered, type LetteredEntry } from './letteredQuestions';

const questions = (text: string) => letteredCuts(text).map(([, question]) => question);

describe('perguntas com letras', () => {
  it.each(fixtures.cases)('$name', ({ text, expected }) => {
    expect(questions(text)).toEqual(expected);
  });

  it.each(fixtures.cases.filter((c) => c.presentation))('apresentação: $name', ({ text, presentation, tail }) => {
    let from = 0;
    const groups = letteredCuts(text).map(([end, question]) => {
      const layout = letteredPresentation(text, from, end, question);
      from = end;
      return layout && {
        prompt: text.slice(...layout.prompt),
        options: layout.options.map(({ letter, title, recommendation, explanation }) =>
          [text.slice(...letter), text.slice(...title), recommendation && text.slice(...recommendation), text.slice(...explanation)]),
      };
    });
    expect(groups).toEqual(presentation);
    expect(text.slice(from)).toBe(tail);
  });

  it('reconhece uma definição depois de outra pergunta, sem confundir link direto', () => {
    const text = '1. Onde?\nA) [Aqui][destino]\nB) Ali\n\n2. Como?\nA) Rápida\nB) Completa\nC) Manual\n\n[destino]: https://example.org';
    expect(hasMarkdownDefinitions(text)).toBe(true);
    expect(hasMarkdownDefinitions('Onde?\nA) [Aqui](https://example.org)\nB) Ali')).toBe(false);
  });

  it('só separa uma recomendação explícita ao fim do rótulo', () => {
    expect(splitRecommendation('Opção (RECOMENDADA) ')).toEqual({ title: 'Opção', recommendation: 'RECOMENDADA' });
    expect(splitRecommendation('Option (Recommended)')).toEqual({ title: 'Option', recommendation: 'Recommended' });
    for (const text of ['Não recomendado', '(Recommended)', 'Usar (Recomendado) como exemplo', 'Usar `(Recomendado)`']) {
      expect(splitRecommendation(text)).toBeNull();
    }
  });

  it.each(fixtures.taps)('toques: $name', ({ steps }) => {
    let entry: LetteredEntry | undefined;
    let text = '';
    for (const { number, letter, expected, ...step } of steps) {
      const result = pickLettered(entry, 'm1', number, letter, step.draft ?? text);
      entry = result.entry;
      text = result.steps.at(-1)!;
      expect(text).toBe(expected);
    }
  });

  it('resposta nova recomeça a escolha e troca o que a anterior pôs no rascunho', () => {
    const first = pickLettered(undefined, 'm1', null, 'A', '');
    const second = pickLettered(first.entry, 'm2', null, 'B', 'A');
    expect(second.steps.at(-1)).toBe('B');
    expect([...second.entry.picks]).toEqual([[null, 'B']]);
    const one = pickLettered(undefined, 'm3', 1, 'A', '');
    const two = pickLettered(one.entry, 'm3', 2, 'B', '1A');
    const single = pickLettered(two.entry, 'm4', null, 'A', '1A 2B');
    expect(single.steps.at(-1)).toBe('A');
    expect(pickLettered(single.entry, 'm4', null, 'B', 'A ou A e pronto').steps.at(-1)).toBe('AB ou A e pronto');
  });

  it('o trecho de cada pergunta acaba depois da última opção e da continuação dela', () => {
    const text = '1. Primeira?\n\n**A) Um** desc\n\n**B) Dois**\nsegue a B\n\n2. Segunda?\n**A) X**\n**B) Y**\nFim.';
    const ends = letteredCuts(text).map(([end]) => end);
    expect(text.slice(0, ends[0])).toBe('1. Primeira?\n\n**A) Um** desc\n\n**B) Dois**\nsegue a B\n');
    expect(text.slice(ends[0], ends[1])).toBe('\n2. Segunda?\n**A) X**\n**B) Y**\nFim.');
  });

  it('as letras na linha da pergunta levam junto a linha que continua a última opção', () => {
    const text = '1. Qual? A) manter; B) trocar\ncontinuação da opção B\n\nDepois.';
    const [[end]] = letteredCuts(text);
    expect(text.slice(0, end)).toBe('1. Qual? A) manter; B) trocar\ncontinuação da opção B\n');
  });

  it('compõe pelo número ou só a letra', () => {
    expect(composeLettered(new Map([[2, 'BC'], [1, 'A']]))).toBe('1A 2BC');
    expect(composeLettered(new Map([[null, 'B']]))).toBe('B');
    expect(composeLettered(new Map())).toBe('');
  });

  it('a mesma pergunta aceita várias letras, e tocar de novo desmarca só aquela', () => {
    const one = toggleLettered(new Map(), 1, 'C');
    expect(composeLettered(toggleLettered(one, 2, 'B'))).toBe('1C 2B');
    const two = toggleLettered(one, 1, 'A');
    expect(composeLettered(two)).toBe('1AC');
    expect(composeLettered(toggleLettered(two, 1, 'C'))).toBe('1A');
    expect(toggleLettered(one, 1, 'C').size).toBe(0);
  });

  it('as respostas só ficam completas com uma letra em cada pergunta', () => {
    const two = questions('1. Um?\n- A) x\n- B) y\n\n2. Dois?\n- A) x\n- B) y');
    expect(letteredComplete(two, undefined)).toBe(false);
    expect(letteredComplete(two, new Map([[1, 'A']]))).toBe(false);
    expect(letteredComplete(two, new Map([[1, 'A'], [2, 'B']]))).toBe(true);
    expect(letteredComplete(questions('Qual?\n- A) x\n- B) y'), new Map([[null, 'B']]))).toBe(true);
    expect(letteredComplete([], new Map())).toBe(false);
  });
});
