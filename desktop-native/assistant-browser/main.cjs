// Navegador do assistente próprio no Linux: um Electron sem janela que entrega cada quadro como textura da placa de vídeo.
// Fala o mesmo CDP por pipe do Chromium do app (lê do fd 3, escreve no 4); o quadro sai no `Page.screencastFrame` com
// `shared` no lugar da imagem. Quem baixa, abre e troca por ele é `src/browser/chromium/fluid.rs`.
const { app, BrowserWindow, dialog, session } = require('electron');
const net = require('net');

// Falha daqui nunca abre janela na tela da pessoa: o app vê o processo sair e usa o Chromium.
dialog.showErrorBox = () => {};
for (const kind of ['uncaughtException', 'unhandledRejection']) process.on(kind, (error) => { console.error('[assistente]', error); app.exit(1); });

const given = (name) => process.argv.find((arg) => arg.startsWith(`--hangar-${name}=`))?.slice(name.length + 10);
const profile = given('profile'), scale = Number(given('scale')) || 1;
if (!profile) throw new Error('falta --hangar-profile');
app.setPath('userData', profile);
app.userAgentFallback = app.userAgentFallback.replace(/ (?!Chrome|Safari|AppleWebKit|Mozilla)[^\s/()]+\/\S+/g, '');
for (const flag of ['ignore-gpu-blocklist', 'disable-background-timer-throttling', 'disable-renderer-backgrounding', 'allow-insecure-localhost']) app.commandLine.appendSwitch(flag);
app.commandLine.appendSwitch('autoplay-policy', 'no-user-gesture-required');
app.commandLine.appendSwitch('password-store', 'basic');

const FPS = 60, FIRST_FRAME_MS = 5000;
const out = new net.Socket({ fd: 4, readable: false, writable: true });
out.on('error', () => app.exit(0));
const send = (message) => out.write(JSON.stringify(message) + '\0');
const pages = new Map(), sessions = new Map();
let microphone = null, created = 0;

const isMicrophone = (kind, origin, media) => kind === 'media' && media.length > 0 && media.every((one) => one === 'audio')
  && microphone !== null && URL.canParse(origin) && new URL(origin).origin === microphone;
// O texto copiado chega ao sistema pelo app, que confere o clique; aqui a página só não pode receber erro.
const allowed = (kind, origin, media) => kind === 'clipboard-sanitized-write' || isMicrophone(kind, origin, media);

function guard() {
  const store = session.defaultSession;
  store.setPermissionRequestHandler((_, kind, answer, details) => answer(allowed(kind, details.securityOrigin ?? details.requestingUrl ?? '', details.mediaTypes ?? [])));
  store.setPermissionCheckHandler((_, kind, origin, details) => allowed(kind, details.securityOrigin ?? origin, details.mediaType ? [details.mediaType] : []));
  store.on('will-download', (event) => event.preventDefault());
}

class Page {
  constructor() {
    this.number = ++created; this.target = `assistant-${this.number}`; this.session = `session-${this.target}`;
    this.size = { width: 1280, height: 800 }; this.casting = false; this.frame = 0; this.sent = null; this.waiting = null; this.first = null;
    this.window = new BrowserWindow({ ...this.size, show: false, frame: false, transparent: true, backgroundColor: '#00000000',
      webPreferences: { offscreen: { useSharedTexture: true, deviceScaleFactor: 1 }, backgroundThrottling: false, sandbox: true } });
    this.web = this.window.webContents;
    this.web.setFrameRate(FPS);
    this.web.on('paint', (event, _, image) => this.paint(event.texture, image));
    // Aba ou janela nova abre no mesmo lugar: não há onde mostrá-la.
    this.web.setWindowOpenHandler(({ url }) => { if (/^https?:/i.test(url)) this.web.loadURL(url).catch(() => {}); return { action: 'deny' }; });
    this.web.debugger.attach('1.3');
    this.web.debugger.on('message', (_, method, params, child) => { if (!child) send({ method, params, sessionId: this.session }); });
    this.web.on('render-process-gone', () => send({ method: 'Inspector.targetCrashed', params: {}, sessionId: this.session }));
    this.window.on('closed', () => this.gone());
    pages.set(this.target, this); sessions.set(this.session, this);
  }

  /** Só há página depois da primeira textura: é ela que prova que a placa daqui serve. O app a experimenta e a solta. */
  async open() {
    const painted = new Promise((resolve, reject) => {
      this.first = { resolve, reject };
      setTimeout(() => reject(new Error('nenhuma textura da placa de vídeo chegou')), FIRST_FRAME_MS);
    });
    await this.web.loadURL('about:blank');
    this.web.invalidate();
    try { return await painted; } catch (error) { this.window.destroy(); throw error; } finally { this.first = null; if (!this.web.isDestroyed()) this.web.stopPainting(); }
  }

  paint(texture, image) {
    if (!texture) {
      // O primeiro aviso de toda página vem vazio; imagem pronta é que diz que a placa ficou de fora.
      if (!image.isEmpty()) this.first?.reject(new Error('o Electron pinta sem a placa de vídeo'));
      return;
    }
    if (this.first) return this.first.resolve(this.deliver(texture));
    if (!this.casting) return texture.release();
    // O que espera a vez é sempre o mais novo: perder o último deixaria a tela parada num quadro velho.
    if (this.sent) { this.waiting?.release(); this.waiting = texture; return; }
    this.cast(texture);
  }

  /** A textura fica com o app até a confirmação. */
  deliver(texture) {
    this.sent?.release();
    this.sent = texture;
    const { handle, codedSize, pixelFormat } = texture.textureInfo, { planes: [plane], modifier } = handle.nativePixmap;
    return { pid: process.pid, fd: plane.fd, stride: plane.stride, offset: plane.offset, modifier: String(modifier), width: codedSize.width, height: codedSize.height, format: pixelFormat };
  }

  cast(texture) {
    const shared = this.deliver(texture);
    send({ method: 'Page.screencastFrame', sessionId: this.session, params: { shared, sessionId: ++this.frame,
      metadata: { deviceWidth: shared.width / scale, deviceHeight: shared.height / scale, scrollOffsetX: 0, scrollOffsetY: 0, offsetTop: 0, pageScaleFactor: 1 } } });
  }

  acked(id) {
    if (id !== this.frame) return;
    const next = this.waiting;
    this.release();
    if (next && this.casting) this.cast(next);
  }

  release(all) {
    this.sent?.release(); this.sent = null;
    if (all) this.waiting?.release();
    this.waiting = null;
  }

  start() { this.release(true); this.casting = true; this.web.startPainting(); this.web.invalidate(); }

  stop() { this.casting = false; this.release(true); this.web.stopPainting(); }

  /** Em px de CSS. A página nasce do tamanho do quadro, e a densidade vem do `Emulation.setDeviceMetricsOverride`. */
  resize(bounds) {
    const width = Math.round(bounds.width * scale), height = Math.round(bounds.height * scale);
    if (!(width > 0 && height > 0) || width === this.size.width && height === this.size.height) return;
    this.size = { width, height };
    this.window.setContentSize(width, height);
  }

  gone() {
    this.release(true);
    pages.delete(this.target); sessions.delete(this.session);
    send({ method: 'Target.targetDestroyed', params: { targetId: this.target } });
  }
}

const found = (target) => { const page = pages.get(target); if (!page) throw new Error('No target with given id found'); return page; };
// Os cookies são do perfil, mas o CDP daqui só existe numa página.
const store = (method) => (params) => { const [page] = pages.values(); if (!page) throw new Error('nenhuma página aberta'); return page.web.debugger.sendCommand(method, params); };

const browser = {
  'Browser.getVersion': () => ({ protocolVersion: '1.3', product: `Chrome/${process.versions.chrome}`, userAgent: app.userAgentFallback, jsVersion: process.versions.v8 }),
  'Browser.setPermission': ({ permission, setting, origin }) => { if (permission?.name === 'microphone') microphone = setting === 'granted' ? origin : null; return {}; },
  'Browser.getWindowForTarget': ({ targetId }) => ({ windowId: found(targetId).number, bounds: {} }),
  'Browser.setWindowBounds': ({ windowId, bounds }) => { found(`assistant-${windowId}`).resize(bounds); return {}; },
  'Browser.close': async () => { session.defaultSession.flushStorageData(); await session.defaultSession.cookies.flushStore(); setImmediate(() => app.exit(0)); return {}; },
  'Storage.getCookies': store('Storage.getCookies'),
  'Storage.setCookies': store('Storage.setCookies'),
  'Target.getTargets': () => ({ targetInfos: [] }),
  'Target.createTarget': async () => { const page = new Page(); return { shared: await page.open(), targetId: page.target }; },
  'Target.attachToTarget': ({ targetId }) => ({ sessionId: found(targetId).session }),
  'Target.closeTarget': ({ targetId }) => { const page = pages.get(targetId); if (page) setImmediate(() => page.window.destroy()); return { success: !!page }; },
};

const own = {
  'Page.startScreencast': (page) => page.start(),
  'Page.stopScreencast': (page) => page.stop(),
  'Page.screencastFrameAck': (page, params) => page.acked(params.sessionId),
  'Page.bringToFront': () => {},
};

async function handle({ id, method, params = {}, sessionId }) {
  try {
    let result = {};
    if (sessionId) {
      const page = sessions.get(sessionId);
      if (!page) throw new Error('Session with given id not found.');
      if (own[method]) own[method](page, params); else result = await page.web.debugger.sendCommand(method, params);
    } else if (browser[method]) result = await browser[method](params);
    send({ id, sessionId, result });
  } catch (error) { send({ id, sessionId, error: { code: -32000, message: error.message } }); }
}

app.on('window-all-closed', () => {});
app.whenReady().then(() => {
  guard();
  const input = new net.Socket({ fd: 3, readable: true, writable: false });
  let rest = Buffer.alloc(0);
  input.on('data', (chunk) => {
    rest = Buffer.concat([rest, chunk]);
    for (let end; (end = rest.indexOf(0)) >= 0; rest = rest.subarray(end + 1)) handle(JSON.parse(rest.subarray(0, end)));
  });
  // Sem o app do outro lado não há para quem existir.
  input.on('close', () => app.exit(0));
});
