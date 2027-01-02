/** Tamanho do texto da pergunta pelo comprimento dela: a curta é título, a longa precisa caber na tela com as opções.
 *  A menor empata com o nome das opções; abaixo disso a pergunta pesaria menos que a resposta. */
export function questionSize(question: string): 'questionShort' | 'questionMedium' | 'questionLong' {
  if (question.length <= 80) return 'questionShort';
  return question.length <= 160 ? 'questionMedium' : 'questionLong';
}
