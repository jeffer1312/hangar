import type { EngineInterface, On } from "claude-code";
import { bridge } from "./bridge";

// Prints de antes e depois da página aberta no navegador da sessão: o antes na primeira edição do turno, o depois
// no Stop. Quem decide se há página local, se o interruptor está ligado e o que mudou é o servidor.
const EDIT_TOOLS = ["Edit", "Write", "MultiEdit", "NotebookEdit"] as const;
// O antes segura a edição: prazo curto, e sem resposta a edição segue sem print.
const BEFORE_MS = 12_000;
// O depois recarrega a página, espera assentar e compara; o Stop espera por ele.
const AFTER_MS = 60_000;

// Teto de voltas do aviso num turno: o agente que edita a cada diferença recebida não fica em laço.
const REPORTS_PER_TURN = 3;

// O antes do turno em curso: toda edição espera por ele, não só a primeira (duas edições na mesma resposta).
let before: Promise<unknown> | null = null;
let reports = 0;

/** Chamado pelo `turn.start` do state.ts (dois arquivos não podem hookar o mesmo evento sem matcher). `fresh`: turno
 *  aberto por mensagem; a continuação depois do aviso do Stop não zera o teto de avisos. */
export function visualTurnStart(fresh: boolean) {
  before = null;
  if (fresh) reports = 0;
}

async function post($: EngineInterface, moment: "before" | "after", ms: number): Promise<string | undefined> {
  const p = bridge();
  if (!p) return undefined;
  try {
    const r = await Promise.race([
      $.http.fetch(`${p.url}/visual`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ sessao: p.sessao, token: p.token, moment }),
      }),
      $.clock.sleep(ms).then(() => null),
    ]);
    if (!r || r.status !== 200) return undefined;
    const { block } = JSON.parse(r.text) as { block?: string | null };
    return block ?? undefined;
  } catch (err) {
    // Sem servidor o turno segue igual: o print é um extra, nunca uma trava.
    $.ui.log(`hangar: print ${moment} da tela não saiu: ${String(err)}`, { to: "debug" });
    return undefined;
  }
}

export function registerVisual(on: On) {
  for (const tool of EDIT_TOOLS) {
    on("tool.call", { tool }, async ($, e, next) => {
      before ??= post($, "before", BEFORE_MS);
      await before;
      return next(e);
    });
  }

  on("classic.Stop", async ($, e, next) => {
    const r = await next(e);
    // Só há depois a pedir com edição desde o último Stop; o Stop que volta do próprio aviso sem nova edição sai aqui.
    if (!before) return r;
    before = null;
    // O depois sai sempre (o par vai ao cartão e ao Contexto); o teto vale só para o aviso que volta ao agente.
    const report = await post($, "after", AFTER_MS);
    if (!report || reports >= REPORTS_PER_TURN) return r;
    reports += 1;
    // Outro hook já bloqueou: o aviso vai junto, não no lugar.
    return { ...r, block: r.block ? `${r.block}\n\n${report}` : report };
  });
}
