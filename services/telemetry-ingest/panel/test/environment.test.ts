// Roda com `npm test`: o ambiente das máquinas (`machine_env`) em cartões com rótulos em português.
import { test } from "node:test";
import assert from "node:assert/strict";
import { envGroups } from "../src/lib/environment.ts";

const env = (key: string, value: string, machines: number) => ({ key, value, machines });

test("cada fato vira cartão no seu grupo, com rótulo legível e faixas na ordem", () => {
  const groups = envGroups([env("os_name", "cachyos", 5), env("os_name", "windows_11", 3), env("cpus", "ge33", 1), env("cpus", "5-8", 4),
    env("install", "package", 6), env("install", "unknown", 2), env("mux", "psmux", 3), env("connect", "on", 2), env("tailscale", "off", 4),
    env("cli_installed", "codex", 7), env("cli_installed", "claude", 8), env("accounts.codex", "2-3", 2), env("accounts.claude", "1", 5),
    env("accounts.claude", "0", 1)]);
  assert.deepEqual(groups.map(g => g.title), ["Sistema e hardware", "Instalação e rede", "Agentes"]);
  const card = (key: string) => groups.flatMap(g => g.cards).find(c => c.key === key)!;
  assert.deepEqual(card("os_name").bars.map(b => b.label), ["CachyOS", "Windows 11"]);
  assert.deepEqual(card("cpus").bars.map(b => b.label), ["5 a 8", "33 ou mais"], "faixa na ordem, não pela contagem");
  assert.deepEqual(card("install").bars.map(b => b.label), ["pacote instalado", "sem informação (versão antiga)"]);
  assert.equal(card("mux").bars[0].label, "psmux (Windows)");
  assert.equal(card("tailscale").bars[0].label, "desligado");
  assert.deepEqual(card("cli_installed").bars.map(b => [b.label, b.value]), [["Claude Code", 8], ["Codex", 7]]);
  assert.deepEqual(groups[2].cards.map(c => c.title), ["Agentes instalados", "Contas do Claude", "Contas do Codex"]);
  assert.deepEqual(card("accounts.claude").bars.map(b => b.label), ["nenhuma", "1"]);
});

test("receptor antigo sem machine_env: nenhum grupo; fato sem dado não vira cartão vazio", () => {
  assert.deepEqual(envGroups([]), []);
  const only = envGroups([env("ram_total", "16-32g", 3), env("os_name", "other", 1)]);
  assert.deepEqual(only.map(g => [g.title, g.cards.map(c => c.key)]), [["Sistema e hardware", ["os_name", "ram_total"]]]);
  assert.equal(only[0].cards[0].bars[0].label, "outro sistema");
});
