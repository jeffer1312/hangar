// Extrator de string crua de interface. Não é um parser: é uma heurística, e falso positivo se resolve
// pondo a string no i18n-allow.json, com a justificativa.
//
// Comentário de bloco e comentário de linha sozinho na linha saem antes da procura de literais, senão
// aspas dentro da prosa contariam como string crua. Comentário no FIM de uma linha de código fica: cortar
// `//` ingenuamente come o resto de strings com https://…, um falso negativo silencioso.
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';

const PT = /[áàâãéêíóôõúüç]|\b(?:de|da|do|das|dos|em|no|na|nos|nas|para|pra|por|com|sem|que|nao|nada|uma|um|os|as|ao|aos|ou|se|ja|so|mais|menos|todo|toda|todos|todas|esta|este|essa|esse|isso|aqui|agora|ainda|depois|antes|quando|onde|como|qual|seu|sua|voce|foi|ser|sao|tem|ver|abrir|fechar|salvar|criar|enviar|copiar|apagar|remover|buscar|carregar|nenhum|nenhuma|sessao|sessoes|arquivo|arquivos|pasta|mensagem|mensagens|configuracao|idioma|tema|fundo|clique|toque)\b/i;
const RUIDO = /[{}()=;]|=>|\bconst\b|\bfunction\b|\breturn\b|^\s*\/\//;
const IDENT = /^[a-z][A-Za-z0-9]*$|^[a-z0-9_]+$|^[a-z0-9-]+$/;
const TECLA = /^(?:Enter|Escape|Tab|Shift|Control|Alt|Backspace|Arrow(?:Up|Down|Left|Right)|Home|End|PageUp|PageDown|Delete)$/;
const PALAVRA = /[A-Za-zÀ-ÿ]{3,}/;

/**
 * @param {string} raizProjeto
 * @returns {Set<string>}
 */
export function carregarPermitidas(raizProjeto) {
  const caminho = join(raizProjeto, 'i18n-allow.json');
  try { return new Set(JSON.parse(readFileSync(caminho, 'utf8'))); }
  catch { return new Set(); }
}

/**
 * @param {string} s
 * @param {Set<string>} permitidas
 * @returns {string | null}
 */
function pareceTexto(s, permitidas) {
  const t = s.trim().replace(/\s+/g, ' ');
  if (t.length < 3 || permitidas.has(t)) return null;
  if (RUIDO.test(t) || IDENT.test(t) || TECLA.test(t)) return null;
  if (!PALAVRA.test(t)) return null;
  if (t.startsWith('$') || t.startsWith('#') || t.startsWith('http')) return null;
  if (PT.test(t) || /^[A-ZÀ-Ý][a-zà-ÿ]+\s/.test(t + ' ')) return t;
  return null;
}

/**
 * @param {string} caminho
 * @param {string} fonte
 * @param {Set<string>} [permitidas]
 * @returns {string[]}
 */
export function escanearArquivo(caminho, fonte, permitidas = new Set()) {
  const achados = [];
  // .tsx: texto solto dentro de JSX (<Text>...</Text>) não está em literal — extrai só o que está entre > e <.
  if (caminho.endsWith('.tsx')) {
    for (const m of fonte.matchAll(/>\s*([^<>{}\n]{3,}?)\s*</g)) {
      const t = pareceTexto(m[1], permitidas);
      if (t) achados.push(t);
    }
  }
  // Comentário de linha sai primeiro: um `/*` dentro dele (ex.: "audio/*") abriria um bloco fantasma que
  // engole código até o próximo `*/` real. Dentro de string ainda abre: limite aceito.
  const semComentario = fonte
    .replace(/^\s*import .*$/gm, '')
    .replace(/^\s*\/\/.*$/gm, '')
    .replace(/\/\*[\s\S]*?\*\//g, ' ');
  for (const m of semComentario.matchAll(/'([^'\\\n]{3,200})'|"([^"\\\n]{3,200})"|`([^`\\$\n]{3,200})`/g)) {
    const t = pareceTexto(m[1] ?? m[2] ?? m[3], permitidas);
    if (t) achados.push(t);
  }
  return achados;
}

/**
 * @param {string} raizSrc
 * @param {Set<string>} [permitidas]
 * @returns {Record<string, string[]>}
 */
export function escanearArvore(raizSrc, permitidas = new Set()) {
  /** @type {Record<string, string[]>} */
  const fora = {};
  /** @param {string} dir */
  const anda = (dir) => {
    for (const nome of readdirSync(dir)) {
      const p = join(dir, nome);
      if (statSync(p).isDirectory()) {
        if (nome === 'paraglide' || nome === 'node_modules' || nome === 'vendor') continue;
        anda(p);
        continue;
      }
      if (!/\.tsx?$/.test(nome) || /\.test\.tsx?$/.test(nome)) continue;
      const rel = relative(raizSrc, p);
      const achados = escanearArquivo(p, readFileSync(p, 'utf8'), permitidas);
      if (achados.length) fora[rel] = achados;
    }
  };
  anda(raizSrc);
  return fora;
}

