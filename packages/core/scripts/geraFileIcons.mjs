// Gera packages/core/src/fileIcons.generated.ts a partir do material-icon-theme (node_modules),
// só os nomes de src/fileIcons.lista.json. O gerado é commitado: o app do computador o lê sem instalar o pacote.
// Rodar: `npm run icons -w @hangar/core`.
import { readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const raiz = dirname(dirname(fileURLToPath(import.meta.url)));
const pacote = dirname(createRequire(import.meta.url).resolve('material-icon-theme/package.json'));
const destino = join(raiz, 'src');
const lista = JSON.parse(readFileSync(join(destino, 'fileIcons.lista.json'), 'utf8'));
const licenca = readFileSync(join(pacote, 'LICENSE'), 'utf8').trim();
const versao = JSON.parse(readFileSync(join(pacote, 'package.json'), 'utf8')).version;

const out = {};
for (const nome of lista) {
  const svg = readFileSync(join(pacote, 'icons', `${nome}.svg`), 'utf8').trim();
  // O cliente desenha o svg como vem: a barreira contra script e handler inline é esta.
  if (/<script|\son[a-z]+\s*=|javascript:/i.test(svg)) throw new Error(`svg suspeito: ${nome}`);
  out[nome] = svg.replace(/>\s+</g, '><');
}

const cabecalho = `// GERADO por scripts/geraFileIcons.mjs — não edite à mão. Fonte: material-icon-theme ${versao}.\n` +
  licenca.split('\n').map((l) => `// ${l}`.trimEnd()).join('\n') + '\n\n';
writeFileSync(join(destino, 'fileIcons.generated.ts'),
  cabecalho + 'export const ICONES: Record<string, string> = ' + JSON.stringify(out, null, 0) + ';\n');
console.log(`${lista.length} ícones gerados (material-icon-theme ${versao})`);
