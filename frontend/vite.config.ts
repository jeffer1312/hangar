import { defineConfig, type PluginOption } from 'vite'
import { svelte } from '@sveltejs/vite-plugin-svelte'
import { paraglideVitePlugin } from '@inlang/paraglide-js'
import { VitePWA } from 'vite-plugin-pwa'
import { build as esbuild } from 'esbuild'
import { fileURLToPath } from 'url'
import { execSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import type { IncomingMessage, ServerResponse } from 'http'

// Versão e data do build, injetadas no bundle (tela Sobre): `0.1.0.2533` = VERSION (à mão) +
// número de commits (build), o mesmo formato do `diag.versao_legivel` do backend, pra as duas
// compararem igual. git falhou (fora de um repo) -> 'dev'; o build não pode morrer por metadata.
const hangarVersion = (() => {
  try {
    const raiz = execSync('git rev-parse --show-toplevel').toString().trim()
    const base = readFileSync(`${raiz}/VERSION`, 'utf-8').trim()
    const n = execSync('git rev-list --count HEAD').toString().trim()
    let sujo = false
    // `top`: o build roda com cwd em frontend/, e pathspec sem âncora seria frontend/frontend/dist.
    try { execSync('git diff --quiet HEAD -- . ":(exclude,top)frontend/dist"') } catch { sujo = true }
    return sujo ? `${base}.${n}-dirty` : `${base}.${n}`
  } catch { return 'dev' }
})()
const hangarBuildDate = new Date().toISOString().slice(0, 10)

// Serve /sw.js DE VERDADE no dev. Sem isto, um PWA que instalou o SW de um build (preview/prod)
// fica PRESO nesse build pra sempre: o update check de /sw.js recebe o fallback HTML do SPA
// (text/html), o browser rejeita como script de SW, o SW velho continua servindo o app shell do
// PRECACHE antigo — e nenhum deploy chega no celular (foi o iPhone rodando o build de 2026-07-18
// enquanto o vite dev tinha código novo). Aqui compilamos o src/sw.ts com precache VAZIO: o SW
// novo instala (skipWaiting), o precache some, e o app volta a puxar tudo da rede (HMR incluso).
// Push continua funcionando — os handlers de push/notificationclick vêm do sw.ts real.
function devServiceWorker(): PluginOption {
  const swSrc = fileURLToPath(new URL('./src/sw.ts', import.meta.url));
  const serveSw = async (req: IncomingMessage, res: ServerResponse, next: (err?: unknown) => void) => {
    // Match exato (não startsWith cru): /sw.jsx ou /sw.json não podem cair aqui.
    const path = req.url?.split('?')[0];
    if (path !== '/sw.js') return next();
    // try/catch obrigatório: connect não espera nem captura a promise do handler — um esbuild
    // rejeitado viraria unhandled rejection (request pendurada, e Node pode derrubar o processo).
    try {
      const out = await esbuild({
        entryPoints: [swSrc],
        bundle: true,
        write: false,
        define: { 'self.__WB_MANIFEST': '[]' }, // dev: nada precacheado -> tudo vem da rede
      });
      res.setHeader('Content-Type', 'text/javascript');
      res.setHeader('Cache-Control', 'no-cache');
      res.end(out.outputFiles[0].text);
    } catch (err) {
      next(err);
    }
  };
  // Só no dev (apply: 'serve') — o preview já serve o dist/sw.js buildado de verdade.
  return { name: 'dev-service-worker', apply: 'serve', configureServer(s) { s.middlewares.use(serveSw); } };
}

// Multi-PC: quando o app (servido por uma origem, ex: casa) fala com o backend de OUTRA maquina
// (ex: trabalho), o browser faz preflight CORS (OPTIONS) por causa do header Authorization. O vite
// proxy repassa o ACAO=* do backend no GET/POST, MAS responde o OPTIONS sozinho (204 SEM CORS) ->
// o browser bloqueia. Este plugin responde o OPTIONS de /api com os headers CORS (token continua
// exigido pelo backend nas chamadas reais — preflight nao carrega credencial).
function apiCorsPreflight(): PluginOption {
  // Mesmo handler no dev (configureServer) e no BUILD servido (configurePreviewServer) -> o
  // `vite preview` se comporta igual ao dev pro preflight de /api.
  const preflight = (req: IncomingMessage, res: ServerResponse, next: () => void) => {
    if (req.method === 'OPTIONS' && req.url?.startsWith('/api')) {
      const reqHeaders = req.headers['access-control-request-headers'] ?? 'authorization,content-type';
      // ECOA o metodo pedido, igual ja se faz com os headers acima. Uma LISTA FIXA aqui ja custou
      // dois bugs: ela nasceu sem PATCH (o /api/config virou POST pra contornar, e o comentario em
      // backend/app/api.py culpou "o proxy na frente do backend" — o proxy era ESTE plugin) e sem
      // PUT, o que derrubava salvar motor, encadear sessao e o sync do cofre com "Failed to fetch"
      // sempre que o servidor alvo era de outra origem. Lista fixa envelhece calada a cada endpoint
      // novo; eco nao envelhece.
      // Ecoar nao afrouxa nada: preflight NAO autoriza — quem decide segue sendo o backend (token +
      // roteamento, que responde 405 em metodo que nao existe), e allow_credentials e false.
      const reqMethod = req.headers['access-control-request-method'] ?? 'GET,POST,PUT,PATCH,DELETE,OPTIONS';
      res.setHeader('Access-Control-Allow-Origin', '*');
      res.setHeader('Access-Control-Allow-Methods', reqMethod);
      res.setHeader('Access-Control-Allow-Headers', reqHeaders);
      // 600s, o mesmo do backend (CORSMiddleware default). Eram 86400: uma resposta de preflight
      // ERRADA ficava colada no navegador por horas, entao o conserto no servidor nao aparecia pra
      // quem ja tinha esbarrado no bug — foi o que aconteceu com o PUT dos motores.
      res.setHeader('Access-Control-Max-Age', '600');
      res.statusCode = 204;
      res.end();
      return;
    }
    next();
  };
  return {
    name: 'api-cors-preflight',
    configureServer(server) { server.middlewares.use(preflight); },
    configurePreviewServer(server) { server.middlewares.use(preflight); },
  };
}

export default defineConfig({
  define: {
    __HANGAR_VERSION__: JSON.stringify(hangarVersion),
    __HANGAR_BUILD_DATE__: JSON.stringify(hangarBuildDate),
  },
  build: {
    // Sourcemap no build de produção porque o diário de uso (lib/diag.ts) grava o stack de erro de
    // JS, e sem o mapa o stack aponta pra uma linha do bundle minificado — inútil pra quem vai
    // achar o defeito, mesmo tendo o repositório: o bundle não corresponde a arquivo nenhum dele.
    // Com o mapa, o par (versão do build + stack) leva ao arquivo e à linha de origem.
    // Custo: arquivos .map ao lado do bundle, baixados só quando alguém abre o devtools. Este app
    // é de uma pessoa por máquina, em LAN/VPN — não há terceiro de quem esconder o código.
    sourcemap: true,
  },
  server: {
    // Bind IPv4 loopback: vite default `localhost` resolve pra ::1 (IPv6-only) nesta maquina,
    // mas o `tailscale serve` proxia pra 127.0.0.1:5173 (IPv4) -> sem isto da 502. Forca IPv4.
    host: '127.0.0.1',
    // Desliga o CORS embutido do vite: ele só libera origens localhost e intercepta o preflight
    // OPTIONS de /api SEM setar Access-Control-Allow-Origin pra origens .ts.net (quebrava o
    // multi-PC cross-origin). Com false, o preflight cai no apiCorsPreflight (plugin) / no backend.
    cors: false,
    // Dev: proxy /api to the backend so the browser talks same-origin — no CORS, and
    // the cp_token cookie reaches the EventSource (SSE). Mirrors the prod reverse-proxy.
    // Leave the Login "URL do servidor" empty in dev so requests stay relative.
    proxy: {
      '/api': {
        target: process.env.HANGAR_BACKEND || 'http://127.0.0.1:8765',
        changeOrigin: true,
        // `ws: true` NAO e detalhe: sem ele o proxy repassa HTTP e SSE e ENGOLE o upgrade de
        // WebSocket — o painel do terminal (unico WS do navegador) abre vazio, com o cursor
        // piscando, e NADA chega no backend. Medido em 18/08/2026 pelo mesmo endereco: pela 8765
        // o primeiro quadro do tmux vem em 267 bytes; pela 5173 o aperto de mao estoura o prazo.
        // Quem acessa pelo tailscale serve (celular, outro PC, Electron) so tem este caminho.
        ws: true,
      },
    },
    // Allow access via the Tailscale MagicDNS host (tailscale serve → this dev server),
    // so the phone can reach it over trusted HTTPS on the tailnet.
    allowedHosts: ['.ts.net'],
  },
  // `vite preview` serve o BUILD na MESMA URL/porta do dev (5173, atras do `tailscale serve`).
  // Espelha o server: proxy /api -> backend (same-origin -> cookie cp_token chega no SSE), hosts do
  // tailnet, porta fixa. Sem isto o preview nao herdaria o proxy (e o app nao falaria com o backend).
  preview: {
    // MESMA variável do backend (CP_LAN_BIND_IP), e loopback por padrão — a postura do projeto é
    // LAN/VPN só quando alguém pede. Sem isto o preview liga em 127.0.0.1 SEMPRE, e num servidor
    // atrás de reverse proxy o front morre: na VPS o traefik do Coolify fala com o vite por
    // host.docker.internal (10.0.0.1), não por loopback — connection refused, com a unit `active` e
    // o systemctl afirmando que está tudo bem. Medido em 09/08/2026 pela sessão da VPS.
    host: process.env.CP_LAN_BIND_IP || '127.0.0.1',
    port: 5173,
    strictPort: true,
    cors: false,
    proxy: {
      // `ws: true` pelo mesmo motivo do server acima: o terminal e WebSocket, e o preview e o que
      // serve o BUILD atras do tailscale serve — sem isto, terminal em branco pra todo mundo que
      // nao esta em localhost:8765.
      '/api': { target: process.env.HANGAR_BACKEND || 'http://127.0.0.1:8765', changeOrigin: true, ws: true },
    },
    // .omniwise.com.br: a VPS (srv1633222) serve o BUILD via preview atrás do traefik do Coolify
    // (Host pocket.omniwise.com.br chega intacto no vite; sem isto o preview responde 403).
    allowedHosts: ['.ts.net', '.omniwise.com.br'],
  },
  plugins: [
    apiCorsPreflight(),
    devServiceWorker(),
    paraglideVitePlugin({
      project: '../project.inlang',
      outdir: './src/paraglide',
      // Sem `emitTsDeclarations`: gerar os `.d.ts` domina o tempo do build, e ninguém os lê (o
      // svelte-check tira os tipos do JSDoc dos `.js`).
      // Cadeia de resolucao: escolha manual (localStorage) manda; sem escolha, segue o idioma do
      // sistema (navigator.languages); sem nada disso, cai no en (o baseLocale). E o que faz
      // "Seguir o sistema" ser so apagar a chave do localStorage.
      strategy: ['localStorage', 'preferredLanguage', 'baseLocale'],
      // Um módulo por idioma, igual ao i18n:compile: um por mensagem são ~8 mil arquivos, que o
      // vitest transforma de novo em cada arquivo de teste. O bundle sai do mesmo tamanho.
      outputStructure: 'locale-modules',
    }),
    svelte(),
    VitePWA({
      registerType: 'autoUpdate',
      strategies: 'injectManifest',
      // srcDir + filename bastam: o plugin resolve `<root>/src/sw.ts` e `<root>/dist/sw.js`
      // ABSOLUTOS a partir daí (options.ts, resolveSwPaths). Não repita esses dois caminhos em
      // `injectManifest` — eles sobrescrevem os do plugin, e ali um caminho RELATIVO é resolvido
      // contra o diretório de onde o build foi chamado, não contra a raiz do front. É o `swDest`
      // que o workbox usa como ORIGEM da leitura (vite-plugin-pwa/dist/vite-build.js: `swSrc:
      // options.injectManifest.swDest`), então com o caminho errado ele lê outro arquivo — ou um
      // resto de build antigo, já sem o marcador — e o build morre com "Unable to find a place to
      // inject the manifest ... swSrc and swDest are configured to the same file" (27/08/2026,
      // numa máquina com o mesmo commit e as mesmas versões em que aqui buildava limpo).
      srcDir: 'src',
      filename: 'sw.ts',
      // O bundle principal passou dos 2 MiB que o workbox precacheia por padrão; acima disso ele
      // DEIXA O ARQUIVO DE FORA do cache offline e falha o build. Um teto, não code-splitting:
      // o app é de uma pessoa em LAN/VPN, e o download é pago uma vez por versão.
      injectManifest: { maximumFileSizeToCacheInBytes: 8 * 1024 * 1024 },
      manifest: {
        name: 'Hangar',
        short_name: 'Hangar',
        display: 'standalone',
        // Desktop: sem barra de título do navegador — os controles da janela viram overlay
        // sobre o app. Quem abre espaço pra eles é --cp-wco-right (app.css). Celular ignora.
        display_override: ['window-controls-overlay'],
        background_color: '#100e11',
        theme_color: '#100e11',
        orientation: 'portrait',
        start_url: '/',
        icons: [
          { src: '/icons/icon-192.png', sizes: '192x192', type: 'image/png', purpose: 'any' },
          { src: '/icons/icon-512.png', sizes: '512x512', type: 'image/png', purpose: 'any' },
          { src: '/icons/icon-180.png', sizes: '180x180', type: 'image/png' },
          { src: '/icons/icon-maskable-512.png', sizes: '512x512', type: 'image/png', purpose: 'maskable' },
        ],
      },
    }),
  ],
})
