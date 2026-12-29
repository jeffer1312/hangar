// Só no `vite dev`: responde as rotas do receptor com dados de exemplo. `/panel/__mock?state=` troca o cenário.
import type { Plugin } from "vite";
import type { ServerResponse } from "node:http";
import { bump, connect, summary, trail } from "./sample";

type State = "normal" | "mixed" | "empty" | "error" | "slow" | "legacy" | "noreleases" | "reading" | "connect_off";

export const mock = (): Plugin => ({
  name: "telemetry-mock",
  configureServer(server) {
    let logged = true, state: State = "normal";
    const streams = new Set<ServerResponse>();
    const limits = new Map<string, number | null>([["jeffersonfelizardo", null]]);
    setInterval(() => {
      bump();
      for (const s of streams) s.write("event: batch\ndata: {}\n\n");
    }, 20000);
    const json = (res: ServerResponse, status: number, body?: unknown) => {
      res.statusCode = status;
      res.setHeader("content-type", "application/json");
      res.end(body === undefined ? "" : JSON.stringify(body));
    };
    server.middlewares.use(async (req, res, next) => {
      const url = new URL(req.url ?? "/", "http://x");
      const p = url.pathname;
      if (p === "/panel/__mock") {
        const s = url.searchParams.get("state");
        if (s) state = s as State;
        if (url.searchParams.has("out")) logged = false;
        return json(res, 200, { state, logged });
      }
      if (!p.startsWith("/panel/data") && !p.startsWith("/panel/trail") && !p.startsWith("/panel/api/") && p !== "/panel/events" && !p.startsWith("/panel/connect")) return next();
      if (p === "/panel/api/login" || p === "/panel/api/join") {
        await new Promise(r => setTimeout(r, 500));
        let body = "";
        for await (const c of req) body += c;
        const { password } = JSON.parse(body || "{}");
        if (p === "/panel/api/login" && password !== "senha-de-exemplo") return json(res, 401, { error: "login" });
        logged = true;
        return json(res, 204);
      }
      if (p === "/panel/api/logout") { logged = false; return json(res, 204); }
      if (!logged) return json(res, 401, { error: "session" });
      if (p === "/panel/api/me") return json(res, 200, { email: "dono@hangar.dev.br" });
      if (p === "/panel/api/invites") return json(res, 200, { path: "/join#" + "ab12".repeat(16), days: 7 });
      if (p === "/panel/events") {
        res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-store" });
        res.write(": ok\n\n");
        streams.add(res);
        req.on("close", () => streams.delete(res));
        return;
      }
      if (state === "slow") await new Promise(r => setTimeout(r, 2500));
      if (state === "error") return json(res, 503, { error: "store" });
      await new Promise(r => setTimeout(r, 250));
      const limited = p.match(/^\/panel\/connect\/accounts\/([^/]+)\/machine-limit$/);
      if (limited) {
        let body = "";
        for await (const c of req) body += c;
        limits.set(limited[1], JSON.parse(body).machine_limit);
        return json(res, 204);
      }
      if (p === "/panel/connect") {
        if (state === "connect_off") return json(res, 503, { error: "connect_off" });
        return json(res, 200, state === "empty" ? { accounts: [], events: [], events_total: 0 } : connect(limits));
      }
      if (p === "/panel/trail") return json(res, 200, trail(url.searchParams.get("machine") ?? "", url.searchParams.get("day") ?? ""));
      const days = Number(url.searchParams.get("days")) || 30;
      if (state === "empty") {
        const s = summary(days);
        return json(res, 200, { ...s, records: [], records_total: 0, transitions: [], transitions_total: 0, trail_days: [], trail_days_total: 0, refusals: { declined: 0, revoked: 0 },
          period: { batches: 0, machines: 0, owners: 0, partial_batches: 0 }, daily: [], env: [], machine_env: [], machines: [], per_owner: [], by_dims: [], by_bucket: [], speed: [], logs: [], trend: [], counters: [] });
      }
      if (state === "mixed") return json(res, 200, summary(days, "mixed"));
      // Versões antigas não informavam a origem dos envios nem os detalhes das falhas.
      if (state === "legacy") {
        const s = summary(days, "legacy");
        const { machines: _m, machine_env: _env, published: _p, period: { owners: _o, ...period }, ...old } = s;
        return json(res, 200, { ...old, period, records: s.records.map(({ trail_last: _t, ctx_first: _f, ctx_last: _l, after: _a, capped: _c, batch: _b, ...r }) => r) });
      }
      // Versões publicadas: a leitura no GitHub falhou desde a subida, ou a primeira ainda não terminou.
      if (state === "noreleases") return json(res, 200, { ...summary(days), published: { channels: {}, error: "http status: 403" } });
      if (state === "reading") return json(res, 200, { ...summary(days), published: { channels: {}, error: null } });
      return json(res, 200, summary(days));
    });
  },
});
