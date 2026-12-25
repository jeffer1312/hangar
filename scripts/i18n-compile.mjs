#!/usr/bin/env node
// `paraglide-js compile` que pula quando nada mudou: entrada (mensagens, settings do projeto,
// versão do Paraglide, argumentos) e saída iguais às do carimbo gravado na última compilação.
// Regravar os mesmos ~11 MB invalidava o cache de transformação do Vite e do vitest a cada rodada.
// Uso: node scripts/i18n-compile.mjs compile <os mesmos argumentos do paraglide-js compile>
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
const opcao = (nome) => {
    const i = args.indexOf(nome);
    if (i < 0 || !args[i + 1]) throw new Error(`i18n-compile: falta ${nome}`);
    return path.resolve(args[i + 1]);
};
const projeto = opcao("--project");
const saida = opcao("--outdir");
const carimbo = path.join(saida, ".compile-stamp.json");

// O Paraglide que o npm script usaria: o node_modules mais próximo do cwd (o pacote não exporta
// o package.json, então a busca é a da resolução do Node, à mão).
let pacote = null;
for (let d = process.cwd(); !pacote; d = path.dirname(d)) {
    const p = path.join(d, "node_modules/@inlang/paraglide-js/package.json");
    if (fs.existsSync(p)) pacote = p;
    else if (d === path.dirname(d)) throw new Error("i18n-compile: @inlang/paraglide-js não instalado");
}
const { version, bin } = JSON.parse(fs.readFileSync(pacote, "utf8"));

function entrada() {
    // Caminhos resolvidos: o core e o app compilam a mesma pasta, cada um com caminhos relativos ao
    // próprio diretório; com os argumentos crus um invalidaria o carimbo do outro a cada rodada.
    const chave = args.map((a, i) => (args[i - 1] === "--project" || args[i - 1] === "--outdir" ? path.resolve(a) : a));
    const h = createHash("sha256").update(version).update("\0").update(JSON.stringify(chave)).update("\0");
    // Este script também: ele escreve parte da saída, e um carimbo de antes dele não a cobre.
    h.update(fs.readFileSync(fileURLToPath(import.meta.url)));
    const settings = fs.readFileSync(path.join(projeto, "settings.json"));
    h.update(settings);
    // As mensagens moram onde o pathPattern do settings aponta (./messages/{locale}.json).
    const padrao = JSON.parse(settings)["plugin.inlang.messageFormat"].pathPattern;
    const pasta = path.resolve(path.dirname(projeto), path.dirname(padrao));
    for (const n of fs.readdirSync(pasta).sort()) h.update(n).update("\0").update(fs.readFileSync(path.join(pasta, n)));
    return h.digest("hex");
}

function arvore() {
    if (!fs.existsSync(saida)) return null;
    const h = createHash("sha256");
    const andar = (d) => {
        for (const n of fs.readdirSync(d).sort()) {
            const p = path.join(d, n);
            if (fs.statSync(p).isDirectory()) andar(p);
            else if (p !== carimbo) h.update(path.relative(saida, p)).update("\0").update(fs.readFileSync(p));
        }
    };
    andar(saida);
    return h.digest("hex");
}

// O TypeScript prefere o .d.ts ao .js vizinho: lê aqui uma assinatura por conjunto de parâmetros, em
// vez de tirar vários tipos por mensagem do JSDoc do _index.js e dos idiomas que ele importa.
function writeCompactTypes() {
    const index = fs.readFileSync(path.join(saida, "messages/_index.js"), "utf8");
    const inputs = new Map(Array.from(index.matchAll(/^\/\*\* @typedef \{(\{.*\})\} (\S+) \*\/$/gm), ([, body, name]) => [name, body]));
    const signatures = new Map();
    const exported = [];
    for (const [, prefix, name, type, input] of index.matchAll(/^(export )?const (\S+) = \/\*\* @type \{(.+?) & import\('\.\.\/runtime\.js'\)\.MessageMetadata<(\S+),/gm)) {
        if (!inputs.has(input)) continue;
        const signature = type.replaceAll(input, () => inputs.get(input));
        if (!signatures.has(signature)) signatures.set(signature, `Message${signatures.size}`);
        exported.push(`${prefix ?? "declare "}const ${name}: ${signatures.get(signature)};`);
    }
    for (const [alias] of index.matchAll(/^export \{ \S+ as ".*" \}$/gm)) exported.push(alias);
    // Formato que as expressões acima não conhecem (Paraglide novo) para aqui, e não num erro de
    // "mensagem não existe" em cada tela.
    const expected = index.match(/^(?:export|const) /gm)?.length ?? 0;
    if (!expected || exported.length !== expected) {
        throw new Error(`i18n-compile: _index.d.ts com ${exported.length} de ${expected} declarações do _index.js`);
    }
    fs.writeFileSync(path.join(saida, "messages/_index.d.ts"), [
        'type LocalizedString = import("../runtime.js").LocalizedString;',
        ...Array.from(signatures, ([signature, name]) => `type ${name} = ${signature};`),
        ...exported,
        "export {};", // sem ele, um arquivo sem apelido exporta também os tipos
    ].join("\n") + "\n");
}

const atual = entrada();
let gravado = null;
try { gravado = JSON.parse(fs.readFileSync(carimbo, "utf8")); } catch {}
if (gravado?.entrada === atual && gravado.saida === arvore()) {
    console.log(`i18n-compile: ${path.relative(process.cwd(), saida) || "."} sem mudança, compilação pulada`);
    process.exit(0);
}
fs.rmSync(carimbo, { force: true });
execFileSync(process.execPath, [path.resolve(path.dirname(pacote), bin["paraglide-js"]), ...args], { stdio: "inherit" });
writeCompactTypes();
fs.writeFileSync(carimbo, JSON.stringify({ entrada: atual, saida: arvore() }) + "\n");
