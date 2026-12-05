import type { EngineInterface, On } from "claude-code";
import { bridge } from "./bridge";

// Prints de antes e depois da página aberta no navegador da sessão: o antes na primeira edição do turno, o depois
// no Stop. Quem decide se há página local, se o interruptor está ligado e o que mudou é o servidor.
const EDIT_TOOLS = ["Edit", "Write", "MultiEdit", "NotebookEdit"] as const;
// O antes segura a edição: prazo curto, e sem resposta a edição segue sem print.
const BEFORE_MS = 12_000;
// O depois recarrega a página, espera assentar e compara; o Stop espera por ele.
const AFTER_MS = 60_000;

let asked = false;

/** Chamado pelo `turn.start` do state.ts: dois arquivos não podem hookar o mesmo evento sem matcher. */
export function visualTurnStart() {
  asked = false;
}

async function post($: EngineInterface, momento: "antes" | "depois", ms: number): Promise<string | undefined> {
  const p = bridge();
  if (!p) return undefined;
  try {
    const r = await Promise.race([
      $.http.fetch(`${p.url}/visual`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ sessao: p.sessao, token: p.token, momento }),
      }),
      $.clock.sleep(ms).then(() => null),
    ]);
    if (!r || r.status !== 200) return undefined;
    const { bloquear } = JSON.parse(r.text) as { bloquear?: string | null };
    return bloquear ?? undefined;
  } catch (err) {
    // Sem servidor o turno segue igual: o print é um extra, nunca uma trava.
    $.ui.log(`hangar: print ${momento} da tela não saiu: ${String(err)}`, { to: "debug" });
    return undefined;
  }
}

export function registerVisual(on: On) {
  for (const tool of EDIT_TOOLS) {
    on("tool.call", { tool }, async ($, e, next) => {
      if (!asked) {
        asked = true;
        await post($, "antes", BEFORE_MS);
      }
      return next(e);
    });
  }

  on("classic.Stop", async ($, e, next) => {
    const r = await next(e);
    // O Stop que volta do próprio aviso já não tem antes pendente.
    if (!asked || (e as { stop_hook_active?: boolean }).stop_hook_active) return r;
    asked = false;
    const report = await post($, "depois", AFTER_MS);
    return report && !r.block ? { ...r, block: report } : r;
  });
}
