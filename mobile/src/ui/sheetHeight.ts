/** Altura da faixa da alça da `Sheet`. */
export const SHEET_HEADER = 16;

/** Conteúdo de folha com rodapé fixo, que ocupa quase a tela toda. A altura é fixa e a folha fica sem `scrollable`: com ele, o
 *  iOS estica a lista até o fim da folha e ela passa por cima do rodapé. */
export const tallSheetHeight = (windowHeight: number) => Math.round(windowHeight * 0.88) - SHEET_HEADER;
