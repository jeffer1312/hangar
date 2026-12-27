export const INSTALL = {
  unix: 'curl -fsSL https://raw.githubusercontent.com/jeffer1312/hangar/main/bootstrap.sh | bash',
  win: 'irm https://raw.githubusercontent.com/jeffer1312/hangar/main/bootstrap.ps1 | iex',
};

export function detectPlatform(ua = '', platform = '', touchPoints = 0) {
  if (/Android|iPhone|iPod|iPad|Mobile/i.test(ua)) return 'phone';
  if (/Mac/i.test(platform) && touchPoints > 1) return 'phone';
  // /Win/ sozinho casa "Darwin" no userAgent do macOS
  if (/Windows|Win32|Win64/i.test(`${ua} ${platform}`)) return 'windows';
  if (/Mac/i.test(`${ua} ${platform}`)) return 'macos';
  return 'linux';
}

export const deviceFor = (platform, ua = '') => {
  if (platform !== 'phone') return platform;
  return /Android/i.test(ua) ? 'android' : 'iphone';
};
export const installFor = (p) => (p === 'windows' ? 'win' : 'unix');
export const nextIndex = (i, n) => (i + 1) % n;
export const prevIndex = (i, n) => (i - 1 + n) % n;

const reducedMotion = () => globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false;

function initTerminal(el) {
  const lines = [...el.querySelectorAll('[data-at]')];
  if (reducedMotion()) { lines.forEach((l) => { l.hidden = false; }); return; }
  let s = 0;
  const paint = () => lines.forEach((l) => { l.hidden = s < Number(l.dataset.at); });
  paint();
  // esconder e mostrar de novo reinicia a animação CSS de digitação de cada linha
  setInterval(() => { s = nextIndex(s, 32); paint(); }, 380);
}

function initInstall(root, platform) {
  const tabs = [...root.querySelectorAll('[data-os]')];
  const code = root.querySelector('[data-cmd]');
  const prompt = root.querySelector('[data-prompt]');
  const btn = root.querySelector('[data-copy]');
  let os = installFor(platform);
  let timer;
  const label = (text, state) => {
    btn.setAttribute('aria-label', text);
    btn.dataset.state = state;
    btn.querySelector('.copy-text').textContent = state === 'idle' ? '' : text;
    clearTimeout(timer);
    if (state !== 'idle') timer = setTimeout(() => label(btn.dataset.labelCopy, 'idle'), 1800);
  };
  const render = () => {
    tabs.forEach((t) => {
      t.setAttribute('aria-selected', String(t.dataset.os === os));
      t.tabIndex = t.dataset.os === os ? 0 : -1;
    });
    code.textContent = INSTALL[os];
    prompt.textContent = os === 'win' ? 'PS>' : '$';
  };
  const pick = (t) => { os = t.dataset.os; render(); label(btn.dataset.labelCopy, 'idle'); };
  tabs.forEach((t) => t.addEventListener('click', () => pick(t)));
  root.querySelector('[role=tablist]').addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return;
    e.preventDefault();
    const f = tabs.indexOf(e.target.closest('[role=tab]'));
    const k = f < 0 ? tabs.findIndex((t) => t.dataset.os === os) : f;
    const t = tabs[e.key === 'ArrowRight' ? nextIndex(k, tabs.length) : prevIndex(k, tabs.length)];
    pick(t);
    t.focus();
  });
  btn.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(INSTALL[os]);
      label(btn.dataset.labelCopied, 'copied');
    } catch {
      // sem permissão de área de transferência: deixa o comando selecionado para Ctrl+C
      getSelection().selectAllChildren(code);
      label(btn.dataset.labelSelected, 'selected');
    }
  });
  render();
}

function initPlatform(platform, device) {
  const key = `label${platform[0].toUpperCase()}${platform.slice(1)}`;
  const mobile = `${device[0].toUpperCase()}${device.slice(1)}`;
  document.querySelectorAll('[data-cta-os]').forEach((a) => {
    // no celular o botão leva direto à loja do aparelho
    const own = platform === 'phone' && a.dataset[`href${mobile}`];
    a.querySelector('.cta-text').textContent = own ? a.dataset[`label${mobile}`] : a.dataset[key];
    if (platform === 'phone') a.setAttribute('href', own || '#celular');
  });
  if (platform === 'phone') document.querySelectorAll('[data-hide-on-phone]').forEach((el) => { el.hidden = true; });
  const mine = [...document.querySelectorAll('[data-platform]')].filter((c) => c.dataset.platform === device);
  mine.forEach((c) => c.classList.add('is-mine'));
  // o navegador não diz se o Mac é Intel ou Apple Silicon, nem a distribuição do Linux: com mais de um cartão, o selo seria palpite
  if (mine.length === 1) mine[0].querySelector('.badge-mine').hidden = false;
  // mover no DOM, não por CSS: Tab e leitor de tela seguem a mesma ordem da tela
  mine[0]?.parentElement.prepend(...mine);
}

// índice do vídeo que toca no grupo: o mais perto do meio da tela, ou o que está sob o mouse; cartão coberto perde a vez
export function mostCentral(boxes, viewport) {
  let winner = -1;
  let least = viewport * 0.8;
  boxes.forEach(({ top, height, covered = 0, hovered = false }, i) => {
    const far = hovered ? -1 : Math.abs(top + height / 2 - viewport / 2) + 2 * viewport * covered;
    if (far < least) { least = far; winner = i; }
  });
  return winner;
}

const play = (v) => { if (v.paused) v.play().catch((err) => { if (err.name !== 'AbortError') v.controls = true; }); };

function initLoopVideos() {
  const vids = [...document.querySelectorAll('video.loop')];
  if (reducedMotion()) { vids.forEach((v) => { v.controls = true; }); return; }
  // vídeo inclinado em 3D derruba quadros: num grupo toca um só, e nenhum enquanto a página rola
  const groups = [...document.querySelectorAll('[data-solo]')];
  const alone = (v) => !v.closest('[data-solo]');
  const visible = new Set();
  const measure = (v) => {
    const { top, height } = v.getBoundingClientRect();
    const card = v.closest('.card,.clip');
    return { top, height, covered: Number(card.style.getPropertyValue('--s')), hovered: card.matches(':hover') };
  };
  const pick = () => {
    for (const v of visible) if (alone(v)) play(v);
    for (const group of groups) {
      const shown = [...visible].filter((v) => group.contains(v));
      const winner = shown[mostCentral(shown.map(measure), innerHeight)];
      for (const v of shown) if (v === winner) play(v); else v.pause();
    }
  };
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (e.isIntersecting) visible.add(e.target);
      else { visible.delete(e.target); e.target.pause(); }
    }
    pick();
  }, { threshold: 0.25 });
  vids.forEach((v) => io.observe(v));
  let rest;
  addEventListener('scroll', () => {
    for (const v of visible) if (!alone(v)) v.pause();
    clearTimeout(rest);
    rest = setTimeout(pick, 140);
  }, { passive: true });
  groups.forEach((g) => g.addEventListener('pointerover', pick));
}

function initTutorials() {
  const section = document.getElementById('tutorials');
  const dialog = section?.querySelector('dialog');
  if (!dialog?.showModal) return;
  const player = dialog.querySelector('video');
  const title = dialog.querySelector('h3');
  const error = dialog.querySelector('.tutorial-error');
  const cards = [...section.querySelectorAll('.tutorial')];
  let active;

  function open(card, fromClick) {
    active = card;
    for (const preview of section.querySelectorAll('.tutorial-cover video')) preview.pause();
    const portrait = matchMedia('(orientation: portrait) and (max-width: 1024px)').matches;
    const url = portrait ? card.dataset.vertical : card.href;
    title.textContent = card.querySelector('.tutorial-title').textContent;
    error.hidden = true;
    error.querySelector('a').href = url;
    dialog.classList.toggle('portrait', portrait);
    player.poster = portrait ? card.dataset.cover : card.querySelector('img').src;
    player.src = url;
    if (!dialog.open) dialog.showModal();
    if (!fromClick) requestAnimationFrame(() => {
      if (dialog.open && !dialog.contains(document.activeElement)) dialog.querySelector('button').focus();
    });
    if (fromClick) player.play().catch((err) => {
      // Os controles continuam disponíveis se o navegador exigir um toque no player.
      if (err.name !== 'NotAllowedError' && err.name !== 'AbortError') error.hidden = false;
    });
  }

  for (const card of cards) {
    const preview = card.querySelector('video');
    const stop = () => {
      preview.pause();
      preview.classList.remove('playing');
    };
    const play = () => {
      if (active || reducedMotion() || navigator.connection?.saveData) return;
      if (!preview.src) preview.src = preview.dataset.src;
      preview.play().catch(stop);
    };
    preview.addEventListener('playing', () => preview.classList.add('playing'));
    preview.addEventListener('pause', () => preview.classList.remove('playing'));
    card.addEventListener('pointerenter', (e) => { if (e.pointerType === 'mouse') play(); });
    card.addEventListener('pointerleave', stop);
    card.addEventListener('focus', () => { if (card.matches(':focus-visible')) play(); });
    card.addEventListener('blur', stop);
    card.addEventListener('click', (e) => {
      if (e.ctrlKey || e.metaKey || e.shiftKey || e.altKey || e.button !== 0) return;
      e.preventDefault();
      stop();
      open(card, true);
    });
  }

  player.addEventListener('error', () => { if (dialog.open) error.hidden = false; });
  dialog.addEventListener('click', (e) => { if (e.target === dialog) dialog.close(); });
  dialog.addEventListener('close', () => {
    if (dialog.open || !active) return;
    player.pause();
    player.removeAttribute('src');
    player.load();
    if (location.hash === '#' + active.id) {
      history.replaceState(history.state, '', '#tutorials');
      active.scrollIntoView({ block: 'nearest' });
    }
    active.focus({ preventScroll: true });
    active = null;
  });
  function fromApp() {
    const card = cards.find((item) => location.hash === '#' + item.id);
    if (card) open(card, false);
    else if (dialog.open) dialog.close();
  }
  addEventListener('hashchange', fromApp);
  fromApp();
}

const whenSeen = (el, fn, options) => new IntersectionObserver((entries) => fn(entries.at(-1).isIntersecting), options).observe(el);

function initHead(head) {
  const paint = () => head.classList.toggle('solid', scrollY > 40);
  addEventListener('scroll', paint, { passive: true });
  paint();
}

function initBrowser(el) {
  whenSeen(el, (on) => el.classList.toggle('in-view', on), { threshold: 0.3 });
}

function initBaton(el) {
  whenSeen(el, (on) => { if (on) el.classList.add('in-view'); }, { threshold: 0.3 });
  const button = el.querySelector('[data-pass]');
  button.addEventListener('click', () => button.setAttribute('aria-pressed', String(el.classList.toggle('passed'))));
}

function initRace(root) {
  const timed = [...root.querySelectorAll('[data-s]')];
  const comma = document.documentElement.lang.startsWith('pt') ? ',' : '.';
  let raf;
  timed.forEach((l) => {
    l.querySelector('.leds').style.setProperty('--t', `${l.dataset.s}s`);
    l.dataset.final = l.querySelector('.lane-val').textContent;
  });
  const run = () => {
    cancelAnimationFrame(raf);
    root.classList.remove('ran');
    void root.offsetWidth;
    root.classList.add('ran');
    const t0 = performance.now();
    const tick = (now) => {
      const s = (now - t0) / 1000;
      let left = false;
      timed.forEach((l) => {
        const open = s >= Number(l.dataset.s);
        l.classList.toggle('open', open);
        l.querySelector('.lane-val').textContent = open ? l.dataset.final : `${s.toFixed(2).replace('.', comma)} s`;
        left ||= !open;
      });
      if (left) raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
  };
  root.querySelector('[data-replay]').addEventListener('click', run);
  if (reducedMotion()) { root.classList.add('ran'); return; }
  let done = false;
  whenSeen(root.querySelector('[data-time]'), (on) => { if (on && !done) { done = true; run(); } }, { threshold: 0.7 });
}

if (typeof document !== 'undefined') {
  document.addEventListener('DOMContentLoaded', () => {
    const platform = detectPlatform(navigator.userAgent, navigator.platform, navigator.maxTouchPoints);
    // uma parte quebrada não pode levar as outras junto
    const safe = (name, fn) => { try { fn(); } catch (e) { console.error(`${name} falhou`, e); } };
    safe('head', () => initHead(document.querySelector('[data-head]')));
    safe('browser', () => document.querySelectorAll('[data-browser]').forEach(initBrowser));
    safe('baton', () => document.querySelectorAll('[data-baton]').forEach(initBaton));
    safe('race', () => document.querySelectorAll('[data-race]').forEach(initRace));
    safe('terminal', () => document.querySelectorAll('[data-terminal]').forEach(initTerminal));
    safe('install', () => document.querySelectorAll('[data-install]').forEach((el) => initInstall(el, platform)));
    safe('platform', () => initPlatform(platform, deviceFor(platform, navigator.userAgent)));
    safe('loopVideos', initLoopVideos);
    // decodificador que cai deixa o vídeo preto: a primeira queda recarrega e segue, a segunda fica só com a capa
    safe('videoErrors', () => document.querySelectorAll('video[poster]').forEach((v) => {
      let falls = 0;
      // no Chrome o vídeo já consta pausado quando o erro chega
      let playing = false;
      ['playing', 'pause'].forEach((type) => v.addEventListener(type, () => { playing = type === 'playing'; }));
      v.addEventListener('error', () => {
        console.error(`vídeo falhou: ${v.currentSrc}`, v.error?.code, v.error?.message);
        if (v.error?.code !== MediaError.MEDIA_ERR_DECODE) return;
        if (++falls > 1) v.removeAttribute('src');
        v.load();
        if (playing && falls === 1) play(v);
      });
    }));
    safe('tutorials', initTutorials);
    // link de âncora dentro de popover não o fecha sozinho
    safe('menu', () => {
      const menu = document.getElementById('site-menu');
      menu.addEventListener('click', (e) => { if (e.target.closest('a')) menu.hidePopover(); });
    });
  });
}
