/** O dado inteiro de `preview`, `pensamento` ou `ferramenta` a partir do último desta conexão (`base`) e do dado do
 *  `<evento>_delta`. As trocas valem uma sobre o resultado da outra. Base ausente ou de outro tamanho lança: quem
 *  chama reconecta, e o servidor recomeça pelo texto inteiro. */
export function applyLiveDelta(base: string | undefined, delta: string): string {
  const { base: size, ops } = JSON.parse(delta) as { base: number; ops: [from: number, del: number, ins: string][] };
  if (base === undefined || base.length !== size) throw new Error('live_delta_without_base');
  return ops.reduce((text, [from, del, ins]) => text.slice(0, from) + ins + text.slice(from + del), base);
}
