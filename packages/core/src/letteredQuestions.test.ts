import { describe, expect, it } from 'vitest';
import fixtures from './letteredQuestions.fixtures.json';
import { composeLettered, letteredComplete, letteredCuts, mergeLettered, toggleLettered } from './letteredQuestions';

const questions = (text: string) => letteredCuts(text).map(([, question]) => question);

describe('perguntas com letras', () => {
  it.each(fixtures.cases)('$name', ({ text, expected }) => {
    expect(questions(text)).toEqual(expected);
  });

  it.each(fixtures.merges)('merge: $name', ({ draft, previous, next, expected }) => {
    expect(mergeLettered(draft, previous, next)).toBe(expected);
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
    expect(composeLettered(new Map([[2, 'B'], [1, 'A']]))).toBe('1A 2B');
    expect(composeLettered(new Map([[null, 'B']]))).toBe('B');
    expect(composeLettered(new Map())).toBe('');
  });

  it('marca, troca e desmarca a letra da pergunta', () => {
    const one = toggleLettered(new Map(), 1, 'A');
    expect(composeLettered(toggleLettered(one, 2, 'B'))).toBe('1A 2B');
    expect(composeLettered(toggleLettered(one, 1, 'C'))).toBe('1C');
    expect(composeLettered(toggleLettered(one, 1, 'A'))).toBe('');
  });

  it('as respostas só ficam completas com uma letra em cada pergunta', () => {
    const two = questions('1. Um?\n- A) x\n- B) y\n\n2. Dois?\n- A) x\n- B) y');
    expect(letteredComplete(two, undefined)).toBe(false);
    expect(letteredComplete(two, new Map([[1, 'A']]))).toBe(false);
    expect(letteredComplete(two, new Map([[1, 'A'], [2, 'B']]))).toBe(true);
    expect(letteredComplete(questions('Qual?\n- A) x\n- B) y'), new Map([[null, 'B']]))).toBe(true);
    expect(letteredComplete([], new Map())).toBe(false);
  });

  it('o merge preserva o que foi digitado', () => {
    expect(mergeLettered('', '', '1A')).toBe('1A');
    expect(mergeLettered('1A obs', '1A', '1A 2B')).toBe('1A 2B obs');
    expect(mergeLettered('obs', '', '1A')).toBe('1A obs');
    expect(mergeLettered('1A obs', '1A', '')).toBe('obs');
    // A pessoa apagou o texto gerado e escreveu outro que só começa igual.
    expect(mergeLettered('Abacaxi', 'A', 'B')).toBe('B Abacaxi');
    // A resposta que a pessoa empurrou para depois é trocada no lugar.
    expect(mergeLettered('Nota: 1A', '1A', '1B')).toBe('Nota: 1B');
    expect(mergeLettered('Nota: 1A fim', '1A', '')).toBe('Nota: fim');
  });
});
