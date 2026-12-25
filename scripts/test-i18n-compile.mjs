#!/usr/bin/env node
// Confere o scripts/i18n-compile.mjs com o Paraglide de verdade, numa cópia do projeto: a saída é
// a mesma da compilação direta mais o _index.d.ts, que o TypeScript lê no lugar do _index.js; a
// segunda chamada não regrava nada, e mudar uma mensagem, a saída ou os argumentos compila de novo.
// Uso (da raiz, com node_modules instalado): node scripts/test-i18n-compile.mjs
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from "typescript";

const raiz = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const wrapper = path.join(raiz, "scripts/i18n-compile.mjs");
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "i18n-compile-"));
let falhou = false;
const falha = (msg) => { console.log(`FALHOU ${msg}`); falhou = true; };

fs.cpSync(path.join(raiz, "project.inlang"), path.join(tmp, "project.inlang"), { recursive: true });
fs.cpSync(path.join(raiz, "messages"), path.join(tmp, "messages"), { recursive: true });
const addMessages = (locale, extra) => {
    const f = path.join(tmp, "messages", `${locale}.json`);
    fs.writeFileSync(f, JSON.stringify({ ...JSON.parse(fs.readFileSync(f, "utf8")), ...extra }, null, 2));
};
for (const locale of ["en", "pt"]) addMessages(locale, { zz_teste_simples: "oi", zz_teste_parametro: "oi {nome}" });
const args = (out, ...extra) => ["--project", path.join(tmp, "project.inlang"), "--outdir", out,
    "--strategy", "baseLocale", "--output-structure", "locale-modules", ...extra];
const roda = (out, ...extra) => execFileSync("node", [wrapper, "compile", ...args(out, ...extra)], { cwd: raiz, stdio: "pipe" });
// Os mesmos argumentos com caminhos relativos a outra pasta, como o core e o app compilam a mesma saída.
const rodaDe = (cwd, out) => execFileSync("node", [wrapper, "compile", ...args(out).map((a) => (path.isAbsolute(a) ? path.relative(cwd, a) : a))], { cwd, stdio: "pipe" });
const direto = (out) => execFileSync(path.join(raiz, "node_modules/.bin/paraglide-js"), ["compile", ...args(out)], { cwd: raiz, stdio: "pipe" });

// Conteúdo e caminho de cada arquivo, menos os dois que só o wrapper escreve.
function arvore(dir) {
    const h = createHash("sha256");
    const andar = (d) => {
        for (const n of fs.readdirSync(d).sort()) {
            const p = path.join(d, n);
            if (fs.statSync(p).isDirectory()) andar(p);
            else if (n !== ".compile-stamp.json" && n !== "_index.d.ts") h.update(path.relative(dir, p)).update("\0").update(fs.readFileSync(p));
        }
    };
    andar(dir);
    return h.digest("hex");
}
// Os tipos como o código os vê: um arquivo que importa as mensagens, conferido pelo TypeScript.
async function checkTypes(out) {
    const use = path.join(tmp, "use.ts");
    fs.writeFileSync(use, `import * as m from "./${path.basename(out)}/messages";
import type { LocalizedString } from "./${path.basename(out)}/runtime";
export const plain: LocalizedString = m.zz_teste_simples();
export const labels: Record<string, () => string> = { plain: m.zz_teste_simples };
export const withInput: LocalizedString = m.zz_teste_parametro({ nome: 1 }, { locale: "pt" });
// @ts-expect-error sem os parâmetros
m.zz_teste_parametro();
// @ts-expect-error parâmetro faltando
m.zz_teste_parametro({});
// @ts-expect-error parâmetro que a mensagem não tem
m.zz_teste_parametro({ nome: 1, outro: 2 });
// @ts-expect-error idioma que o projeto não tem
m.zz_teste_simples({}, { locale: "xx" });
`);
    const program = ts.createProgram([use], {
        strict: true, noEmit: true, allowJs: true, skipDefaultLibCheck: true, types: [],
        target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext, moduleResolution: ts.ModuleResolutionKind.Bundler,
    });
    const diagnostics = ts.getPreEmitDiagnostics(program);
    if (diagnostics.length) falha(`tipos:\n${ts.formatDiagnostics(diagnostics, ts.createCompilerHost({}))}`);
    const types = program.getSourceFiles().find((f) => f.fileName.endsWith("/messages/_index.d.ts"));
    if (!types) return falha("o TypeScript não leu o _index.d.ts");
    const checker = program.getTypeChecker();
    const typed = new Set(checker.getExportsOfModule(checker.getSymbolAtLocation(types)).map((s) => s.name));
    const real = Object.keys(await import(pathToFileURL(path.join(out, "messages/_index.js")).href));
    const missing = real.filter((name) => !typed.has(name));
    if (missing.length || typed.size !== real.length) {
        falha(`_index.d.ts com ${typed.size} exportações, _index.js com ${real.length}; faltam: ${missing.slice(0, 5).join(", ")}`);
    }
}
const mtimes = (dir) => fs.readdirSync(path.join(dir, "messages")).sort()
    .map((n) => fs.statSync(path.join(dir, "messages", n)).mtimeMs).join(",");

try {
    const outW = path.join(tmp, "out-wrapper"), outD = path.join(tmp, "out-direto");
    roda(outW);
    direto(outD);
    if (arvore(outW) !== arvore(outD)) falha("saída do wrapper difere da compilação direta");
    await checkTypes(outW);

    const antes = mtimes(outW);
    const saida = roda(outW).toString();
    if (mtimes(outW) !== antes) falha("segunda chamada sem mudança regravou a saída");
    if (!saida.includes("sem mudança")) falha(`segunda chamada não avisou que pulou: "${saida.trim()}"`);

    const deOutraPasta = rodaDe(path.join(raiz, "scripts"), outW).toString();
    if (mtimes(outW) !== antes) falha("mesma saída com caminhos relativos a outra pasta regravou");
    if (!deOutraPasta.includes("sem mudança")) falha(`caminhos relativos a outra pasta não pularam: "${deOutraPasta.trim()}"`);

    addMessages("en", { zz_teste_carimbo: "carimbo" });
    roda(outW);
    if (!fs.readFileSync(path.join(outW, "messages/en.js"), "utf8").includes("carimbo")) falha("mensagem nova não recompilou");

    fs.appendFileSync(path.join(outW, "messages/pt.js"), "\n// mexido\n");
    roda(outW);
    if (fs.readFileSync(path.join(outW, "messages/pt.js"), "utf8").includes("// mexido")) falha("saída alterada à mão não recompilou");

    for (const n of ["_index.js", "_index.d.ts"]) {
        fs.rmSync(path.join(outW, "messages", n));
        roda(outW);
        if (!fs.existsSync(path.join(outW, "messages", n))) falha(`${n} apagado não recompilou`);
    }

    roda(outW, "--no-emit-readme");
    if (fs.existsSync(path.join(outW, "README.md"))) falha("argumento novo não recompilou");
} finally {
    fs.rmSync(tmp, { recursive: true, force: true });
}
if (falhou) process.exit(1);
console.log("ok: i18n-compile");
