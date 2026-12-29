const { readFileSync, watch, writeFileSync } = require('node:fs');
const path = require('node:path');

const defaultMessagesDir = path.resolve(__dirname, '../../messages');
const defaultOutputDir = __dirname;
const SIMPLE_PLACEHOLDER = /\{[A-Za-z0-9_]+\}/g;
const VALID_KEY = /^[A-Za-z_][A-Za-z0-9_]*$/;

function readLocaleMap(filePath) {
  const parsed = JSON.parse(readFileSync(filePath, 'utf8'));
  const clean = Object.create(null);
  for (const [key, value] of Object.entries(parsed)) {
    if (key === '$schema') continue;
    if (!VALID_KEY.test(key)) throw new Error(`build-mobile-messages: chave não suportada "${key}" em ${filePath}`);
    if (typeof value !== 'string') throw new Error(`build-mobile-messages: valor não-string em "${key}" (${filePath})`);
    const stripped = value.replace(SIMPLE_PLACEHOLDER, '');
    if (stripped.includes('{') || stripped.includes('}')) {
      throw new Error(`build-mobile-messages: sintaxe complexa não suportada em "${key}" (${filePath})`);
    }
    clean[key] = value;
  }
  return clean;
}

function writeIfChanged(filePath, content) {
  let previous;
  try { previous = readFileSync(filePath, 'utf8'); } catch (error) { if (error.code !== 'ENOENT') throw error; }
  if (previous !== content) writeFileSync(filePath, content);
}

/**
 * Gera um arquivo JSON por idioma contendo uma única string JSON serializada.
 * No Hermes, a string fica na tabela UTF-8 do bytecode (sem gerar milhares de funções ou
 * instruções de objeto) e só o idioma ativo é parseado via JSON.parse na RAM.
 */
function generateMobileMessages(messagesDir = defaultMessagesDir, outputDir = defaultOutputDir) {
  const en = readLocaleMap(path.join(messagesDir, 'en.json'));
  const ptRaw = readLocaleMap(path.join(messagesDir, 'pt.json'));
  // Mesmo fallback do Paraglide (baseLocale = en): chave nova ainda só em en não vira string vazia em pt.
  const pt = Object.create(null);
  for (const key of Object.keys(en)) pt[key] = Object.prototype.hasOwnProperty.call(ptRaw, key) ? ptRaw[key] : en[key];
  for (const key of Object.keys(ptRaw)) if (!Object.prototype.hasOwnProperty.call(pt, key)) pt[key] = ptRaw[key];

  const writeDict = (locale, dict) => {
    const output = path.join(outputDir, `${locale}.generated.json`);
    const content = JSON.stringify(JSON.stringify(dict)) + '\n';
    writeIfChanged(output, content);
    return output;
  };
  return {
    pt: writeDict('pt', pt),
    en: writeDict('en', en),
  };
}

function watchMobileMessages(messagesDir = defaultMessagesDir, outputDir = defaultOutputDir) {
  return watch(messagesDir, { persistent: false }, (_event, filename) => {
    if (filename === 'pt.json' || filename === 'en.json') generateMobileMessages(messagesDir, outputDir);
  });
}

module.exports = { generateMobileMessages, watchMobileMessages };
if (require.main === module) generateMobileMessages();
