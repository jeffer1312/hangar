const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
const finePointer = matchMedia('(hover: hover) and (pointer: fine)').matches;
// o contrário do @media que põe o topo em coluna no site.css
const wide = matchMedia('(min-width: 900px) and (min-height: 440px)');

const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];
const clamp = (v, min = 0, max = 1) => Math.min(max, Math.max(min, v));
const mix = (from, to, t) => from + (to - from) * t;
const span = (v, from, to) => clamp((v - from) / (to - from));
const smooth = (t) => t * t * (3 - 2 * t);
const easeOut = (t, power) => 1 - (1 - t) ** power;
// fração do caminho até o alvo neste quadro, igual em qualquer taxa de quadros
const follow = (dt, speed) => 1 - Math.exp(-dt * speed);

const frames = [];
const near = (el, margin = 0) => {
  const r = el.getBoundingClientRect();
  return r.bottom > -margin && r.top < innerHeight + margin ? r : null;
};
const pinned = (r, pinHeight) => clamp(-r.top / Math.max(1, r.height - pinHeight));
// tela baixa ou menos movimento: o site.css solta a cena, que rola normal e já nasce pronta
const unpinned = (pin) => getComputedStyle(pin).position !== 'sticky';
const whenSeen = (el, fn, options) => new IntersectionObserver((entries) => fn(entries.at(-1).isIntersecting), options).observe(el);
const onceSeen = (els, fn, options) => {
  const seen = new IntersectionObserver((entries) => entries.forEach(({ isIntersecting, target }) => {
    if (!isIntersecting) return;
    seen.unobserve(target);
    fn(target);
  }), options);
  els.forEach((el) => seen.observe(el));
};
const replay = (el, name) => { el.classList.remove(name); void el.offsetWidth; el.classList.add(name); };
const setVars = (el, vars) => Object.entries(vars).forEach(([name, value]) => el.style.setProperty(name, value));
const play = (video) => video.play().catch((e) => { if (e.name !== 'AbortError') video.controls = true; });

const pointer = { x: innerWidth / 2, y: innerHeight / 2, seen: false };
addEventListener('pointermove', (e) => {
  if (e.pointerType !== 'touch') Object.assign(pointer, { x: e.clientX, y: e.clientY, seen: true });
}, { passive: true });

function splitWords(root) {
  let i = 0;
  const wrap = (word) => {
    const outer = document.createElement('span');
    const inner = document.createElement('span');
    outer.className = 'wd';
    inner.textContent = word;
    inner.style.setProperty('--i', i++);
    outer.append(inner);
    return outer;
  };
  const walk = (node) => {
    for (const child of [...node.childNodes]) {
      if (child.nodeType === Node.ELEMENT_NODE) walk(child);
      if (child.nodeType !== Node.TEXT_NODE) continue;
      const parts = child.textContent.split(/(\s+)/).filter(Boolean);
      child.replaceWith(...parts.map((part) => (part.trim() ? wrap(part) : ' ')));
    }
  };
  walk(root);
}

/* As seis peças têm peso: flutuam, caem, quicam, desviam do mouse, batem umas nas outras e podem ser jogadas.
   Cada cena diz onde elas ficam com <i data-slot>, e como chegam lá com data-mode (float, drop ou dock). */
const TILE = 128;
const GRAVITY = 4300;
// spring, loose (recém-jogada) e twist: força e freio; dodge: força do desvio do mouse e quanto dela vale na vertical
const MODES = {
  float: { spring: [58, 8.4], loose: [6, 0.9], twist: [70, 8], dodge: [21000, 1], lean: 1, bob: 11, sway: 4 },
  dock: { spring: [170, 21], loose: [6, 0.9], twist: [70, 8], lean: 1, bob: 0, sway: 0, docked: true },
  drop: { spring: [62, 9], loose: [7, 1.2], twist: [150, 13], dodge: [5200, 0.2], lean: 0.4, bob: 0, sway: 0, falls: true },
};
const tiles = [];
const tileOf = (key) => tiles.find((tile) => tile.key === key);

function hop(tile, lift = 760) {
  tile.vy -= lift;
  tile.vx += (Math.random() - 0.5) * 260;
  tile.vr += (Math.random() < 0.5 ? -1 : 1) * 420;
  replay(tile.el, 'ping');
}

function initTiles() {
  const main = $('main');
  const box = $('[data-tiles]');
  const scenes = $$('[data-scene]').map((el) => ({
    el,
    mode: MODES[el.dataset.mode || 'float'],
    slots: Object.fromEntries($$('[data-slot]', el).map((slot) => [slot.dataset.slot, slot])),
  }));
  $$('.tile', box).forEach((el, order) => tiles.push({
    el, order, key: el.dataset.tile, face: el.firstElementChild,
    // centro dentro do <main>, giro em graus e escala, com as velocidades e os alvos
    x: 0, y: 0, r: 0, s: 0,
    vx: 0, vy: 0, vr: 0, vs: 0,
    tx: 0, ty: 0, tr: 0, ts: 0,
    tiltX: 0, tiltY: 0, lit: null,
    scene: null, slot: null, landed: false, due: Infinity,
    held: false, looseUntil: 0, grabX: 0, grabY: 0,
  }));
  let current = null;
  let size = {};

  const slotOf = (tile) => tile.scene?.slots[tile.key];
  const measure = (slot, bounds) => {
    const r = slot.getBoundingClientRect();
    return { tx: r.left + r.width / 2 - bounds.left, ty: r.top + r.height / 2 - bounds.top, scale: r.width / TILE };
  };
  const setLanded = (tile, landed) => {
    tile.landed = landed;
    slotOf(tile)?.closest('li')?.classList.toggle('landed', landed);
  };

  function enter(tile, scene, bounds) {
    const first = !tile.scene;
    if (!first) setLanded(tile, false);
    tile.scene = scene;
    tile.el.classList.add('live');
    const slot = slotOf(tile);
    if (!slot) return;
    const { tx, ty, scale } = measure(slot, bounds);
    const top = -bounds.top;
    // a rolagem pulou longe: entra pela borda da tela em vez de cruzar a página
    const far = innerHeight * 1.5;
    if (first) Object.assign(tile, { x: tx + (Math.random() - 0.3) * 420, y: top - 180 - tile.order * 40, vy: 500, r: (Math.random() - 0.5) * 90, s: scale });
    else if (tile.y < ty - far) Object.assign(tile, { x: tx + (Math.random() - 0.5) * 300, y: top - 200 - tile.order * 60, vy: 300 });
    else if (tile.y > ty + far) Object.assign(tile, { x: tx + (Math.random() - 0.5) * 300, y: top + innerHeight + 200, vy: -300 });
  }

  function aim(tile, bounds, resized) {
    const slot = slotOf(tile);
    if (!slot) { tile.ts = 0; return; }
    const { tx, ty, scale } = measure(slot, bounds);
    // encaixada ou com a página mudando de tamanho, anda junto com o lugar; a mola fica só para a chegada
    if ((resized || tile.scene.mode.docked) && tile.slot === slot) { tile.x += tx - tile.tx; tile.y += ty - tile.ty; }
    const waiting = slot.closest('.js [data-in]:not(.in)');
    Object.assign(tile, { slot, tx, ty, tr: Number(slot.dataset.r) || 0, ts: waiting ? 0 : scale });
  }

  function settle(tile) {
    Object.assign(tile, { x: tile.tx, y: tile.ty, r: tile.tr, s: tile.ts });
    if (tile.scene && !tile.landed) setLanded(tile, true);
  }

  function move(tile, h, t, mx, my) {
    const { mode } = tile.scene;
    let lean = clamp(tile.vx * 0.028, -30, 30);
    let ax;
    let ay;
    if (tile.held) {
      ax = (mx + tile.grabX - tile.x) * 620 - tile.vx * 34;
      ay = (my + tile.grabY - tile.y) * 620 - tile.vy * 34;
    } else {
      const [pull, drag] = t < tile.looseUntil ? mode.loose : mode.spring;
      ax = (tile.tx + Math.sin(t * 0.8 + tile.order * 2.1) * mode.bob - tile.x) * pull - tile.vx * drag;
      ay = (tile.ty + Math.cos(t * 0.95 + tile.order * 1.4) * mode.bob - tile.y) * pull - tile.vy * drag;
      // abaixo do chão, porque a página rolou: sobe por mola em vez de cair
      if (mode.falls) ay = tile.y > tile.ty + 3 ? (tile.ty - 70 - tile.y) * 80 - tile.vy * 8 : GRAVITY;
      lean = lean * mode.lean + Math.sin(t * 0.7 + tile.order * 1.9) * mode.sway;
    }
    if (finePointer && pointer.seen && !tile.held && mode.dodge) {
      const dx = tile.x - mx;
      const dy = tile.y - my;
      const d = Math.hypot(dx, dy) || 1;
      const reach = 74 + tile.s * TILE * 0.62;
      // com o mouse em cima da peça ela para, senão não dá para pegar
      if (d < reach && d > tile.s * TILE * 0.5) {
        const push = (1 - d / reach) ** 2 * mode.dodge[0];
        ax += (dx / d) * push;
        ay += (dy / d) * push * mode.dodge[1];
      }
    }
    const before = tile.y;
    tile.vx += ax * h;
    tile.vy += ay * h;
    tile.x += tile.vx * h;
    tile.y += tile.vy * h;
    if (mode.falls && !tile.held && before <= tile.ty + 0.5 && tile.y >= tile.ty) {
      tile.y = tile.ty;
      const bounces = tile.vy > 190;
      if (bounces) tile.vr += (Math.random() - 0.5) * Math.min(700, tile.vy * 0.5);
      tile.vy *= bounces ? -0.36 : 0;
      if (!tile.landed) setLanded(tile, true);
    }
    const [twist, twistDrag] = mode.twist;
    tile.vr += ((tile.tr + lean - tile.r) * twist - tile.vr * twistDrag) * h;
    tile.r += tile.vr * h;
    tile.vs += ((tile.ts * (tile.held ? 1.1 : 1) - tile.s) * 190 - tile.vs * 20) * h;
    tile.s = Math.max(0, tile.s + tile.vs * h);
  }

  function collide(a, b) {
    if (!a.scene || !b.scene || a.scene.mode.docked || b.scene.mode.docked) return;
    const dx = b.x - a.x;
    const dy = b.y - a.y;
    const d = Math.hypot(dx, dy) || 1;
    const overlap = (a.s + b.s) * TILE * 0.52 - d;
    if (overlap <= 0) return;
    const nx = dx / d;
    const ny = dy / d;
    // a peça na mão não cede: a outra leva o empurrão inteiro
    const shareA = a.held ? 0 : b.held ? 1 : 0.5;
    const shareB = 1 - shareA;
    a.x -= nx * overlap * shareA;
    a.y -= ny * overlap * shareA;
    b.x += nx * overlap * shareB;
    b.y += ny * overlap * shareB;
    const approach = (b.vx - a.vx) * nx + (b.vy - a.vy) * ny;
    if (approach >= 0) return;
    const hit = -approach * 0.86;
    a.vx -= nx * hit * shareA;
    a.vy -= ny * hit * shareA;
    a.vr -= ny * hit * 0.5;
    b.vx += nx * hit * shareB;
    b.vy += ny * hit * shareB;
    b.vr += nx * hit * 0.5;
  }

  function paint(tile, mx, my, dt) {
    const dx = mx - tile.x;
    const dy = my - tile.y;
    const lit = finePointer && pointer.seen && tile.s > 0.2 && Math.hypot(dx, dy) < 330;
    const ease = follow(dt, 11);
    tile.tiltX += ((lit ? clamp(-dy / 7, -24, 24) : 0) - tile.tiltX) * ease;
    tile.tiltY += ((lit ? clamp(dx / 7, -24, 24) : 0) - tile.tiltY) * ease;
    const left = (tile.x - TILE / 2).toFixed(2);
    const top = (tile.y - TILE / 2).toFixed(2);
    tile.el.style.transform = `translate3d(${left}px,${top}px,0) rotate(${tile.r.toFixed(2)}deg) scale(${tile.s.toFixed(4)})`;
    tile.face.style.transform = `perspective(520px) rotateX(${tile.tiltX.toFixed(2)}deg) rotateY(${tile.tiltY.toFixed(2)}deg)`;
    if (lit) setVars(tile.face, { '--gx': `${(50 + tile.tiltY * 2.4).toFixed(1)}%`, '--gy': `${(50 - tile.tiltX * 2.4).toFixed(1)}%` });
    if (lit !== tile.lit) { tile.lit = lit; tile.face.style.setProperty('--go', lit ? 1 : 0.35); }
  }

  box.addEventListener('pointerdown', (e) => {
    if (e.button) return;
    const el = e.target.closest('.tile');
    const tile = tileOf(el.dataset.tile);
    if (e.pointerType === 'touch') { hop(tile); return; }
    e.preventDefault();
    const bounds = main.getBoundingClientRect();
    const start = { x: e.clientX, y: e.clientY };
    let moved = false;
    Object.assign(tile, { held: true, grabX: tile.x - (e.clientX - bounds.left), grabY: tile.y - (e.clientY - bounds.top) });
    el.setPointerCapture(e.pointerId);
    const track = (ev) => { moved ||= Math.hypot(ev.clientX - start.x, ev.clientY - start.y) > 5; };
    const release = () => {
      tile.held = false;
      if (moved) tile.looseUntil = performance.now() / 1000 + 0.9; else hop(tile);
      el.removeEventListener('pointermove', track);
      ['pointerup', 'pointercancel'].forEach((type) => el.removeEventListener(type, release));
    };
    el.addEventListener('pointermove', track);
    ['pointerup', 'pointercancel'].forEach((type) => el.addEventListener(type, release));
  });

  const still = (tile) => tile.due === Infinity
    && ['x', 'y', 'r', 's'].every((axis) => Math.abs(tile[axis] - tile[`t${axis}`]) + Math.abs(tile[`v${axis}`]) < 0.01);

  frames.push((dt, t) => {
    const scene = scenes.findLast(({ el }) => el.getBoundingClientRect().top < innerHeight * 0.6) ?? scenes[0];
    if (scene !== current) {
      tiles.forEach((tile) => { tile.due = t + (current ? tile.order * 0.055 : 0.55 + tile.order * 0.11); });
      // os nomes ficam à vista na cena que as peças deixaram e nas que a rolagem pulou
      [current, ...scenes.slice(0, scenes.indexOf(scene))].forEach((left) => left?.el.classList.add('seen'));
      current = scene;
    }
    const bounds = main.getBoundingClientRect();
    const resized = bounds.width !== size.width || bounds.height !== size.height;
    size = bounds;
    // cena fora da tela e peças paradas nela: nada a medir nem pintar
    if (!resized && !near(scene.el) && tiles.every(still)) return;
    const mx = pointer.x - bounds.left;
    const my = pointer.y - bounds.top;
    for (const tile of tiles) {
      if (t >= tile.due) { enter(tile, scene, bounds); tile.due = Infinity; }
      aim(tile, bounds, resized);
    }
    if (reduced) tiles.forEach(settle);
    else {
      for (let step = 0; step < 2; step++) {
        for (const tile of tiles) if (tile.scene) move(tile, dt / 2, t, mx, my);
        for (let i = 0; i < tiles.length; i++) for (let j = i + 1; j < tiles.length; j++) collide(tiles[i], tiles[j]);
      }
    }
    for (const tile of tiles) if (tile.scene) paint(tile, mx, my, dt);
  });
}

function initHero() {
  const hero = $('.hero');
  const pin = $('.hero-pin');
  const copy = $('.hero-copy');
  const win = $('.rig-win');
  const phone = $('.rig-phone');
  const toast = $('.toast');
  const title = $('h1');
  splitWords(title);
  requestAnimationFrame(() => requestAnimationFrame(() => title.classList.add('in')));
  $$('.lead .ag').forEach((name, i) => name.addEventListener('pointerenter', () => { if (tiles[i]?.scene) hop(tiles[i], 620); }));
  let nod = 0;
  $$('.hero .btn-quiet').forEach((button) => button.addEventListener('pointerenter', () => { nod = 1; }));

  // um vídeo por vez: o celular recebe a pergunta, depois a janela segue; com a janela no centro, só ela
  const winVideo = $('video', win);
  const phoneVideo = $('video', phone);
  let turn = phoneVideo;
  let live = null;
  const stage = (video) => {
    if (reduced || video === live) return;
    live?.pause();
    live = video;
    if (video) play(video);
  };
  if (!reduced) {
    winVideo.currentTime = 6;
    phoneVideo.addEventListener('ended', () => { turn = winVideo; });
    // solta a vez e o próximo quadro escolhe: com a janela no centro, é ela que recomeça
    winVideo.addEventListener('ended', () => { turn = phoneVideo; live = null; });
  }

  wide.addEventListener('change', () => [pin, win, phone, copy].forEach((el) => el.removeAttribute('style')));
  let progress = 0;
  // sem a classe js a página já apareceu inteira: a janela não some para entrar de novo
  let age = document.documentElement.classList.contains('js') ? 0 : 9;
  let lookX = 0;
  let lookY = 0;
  frames.push((dt) => {
    const r = near(hero);
    stage(r && (wide.matches && progress > 0.4 ? winVideo : turn));
    if (!r || !wide.matches) return;

    const W = pin.clientWidth;
    const H = pin.clientHeight;
    const winW = win.offsetWidth;
    const winH = win.offsetHeight;
    const phoneW = phone.offsetWidth;
    const phoneH = phone.offsetHeight;
    const toastW = toast.offsetWidth;
    progress += ((unpinned(pin) ? 0 : pinned(r, H * 1.12)) - progress) * follow(dt, 12);
    age = reduced ? 9 : age + dt;
    lookX += (reduced ? 0 : pointer.x / innerWidth - 0.5 - lookX) * follow(dt, 5);
    lookY += (reduced ? 0 : pointer.y / innerHeight - 0.5 - lookY) * follow(dt, 5);
    nod *= Math.exp(-dt * 3.2);
    const e = smooth(progress);
    const loose = 1 - e;
    pin.style.setProperty('--p', e.toFixed(4));

    const winIn = easeOut(span(age, 0.15, 1.6), 4);
    const winX = mix(W * 0.785, W / 2, e) - winW / 2 - lookX * 26 * loose;
    const winY = mix(H * 0.56, H / 2 + 30, e) + (1 - winIn) * 340 - winH / 2 - lookY * 18 * loose;
    const winRx = mix(17, 0, e) + (1 - winIn) * 46 - lookY * 9 * loose;
    const winRy = mix(-25, 0, e) + lookX * 13 * loose;
    const winScale = mix(Math.min(W * 0.58, 1060) / winW, 1, e);
    win.style.transform = `translate(${winX}px,${winY}px) perspective(1700px) rotateX(${winRx}deg) rotateY(${winRy}deg) rotateZ(${mix(6.5, 0, e)}deg) scale(${winScale})`;
    win.style.opacity = winIn;
    win.style.inset = phone.style.inset = '0 auto auto 0';

    const phoneIn = easeOut(span(age, 0.45, 1.9), 4);
    const phoneX = mix(W * 0.872, Math.min(W / 2 + winW / 2 - phoneW * 0.3, W - phoneW * 0.56), e) - lookX * 62 * loose;
    const phoneY = mix(H * 0.57, H / 2 + 60, e) + (1 - phoneIn) * 620 - lookY * 40 * loose;
    const phoneRz = mix(9, 0, e) + lookX * 5 * loose + Math.sin(nod * 14) * nod * 9;
    phone.style.transform = `translate(${phoneX - phoneW / 2}px,${phoneY - phoneH / 2}px) perspective(1400px) rotateY(${mix(-9, 0, e)}deg) rotateZ(${phoneRz}deg) scale(${mix(1, 0.84, e)})`;
    phone.style.opacity = Math.min(1, phoneIn * 1.6);

    const copyOut = span(progress, 0.06, 0.46);
    copy.style.opacity = 1 - copyOut;
    copy.style.transform = `translateY(calc(-50% - ${smooth(copyOut) * 130}px))`;
    copy.style.visibility = copyOut > 0.98 ? 'hidden' : '';

    const toastIn = span(age, 2.5, 3);
    const toastOpacity = clamp(toastIn * 3) * (1 - span(age, 7.4, 7.8)) * (1 - span(progress, 0.04, 0.16));
    const toastPop = toastIn < 1 ? 1 - Math.cos(toastIn * 9) * Math.exp(-toastIn * 5) : 1;
    const toastX = phoneX - phoneW * 0.5 - toastW * 0.55;
    toast.style.opacity = toastOpacity;
    toast.style.transform = `translate(${toastX}px,${phoneY - phoneH * 0.27}px) rotate(${phoneRz - 11}deg) scale(${toastOpacity ? toastPop : 0.6})`;
  });
}

function initPain(section) {
  const words = $$('.w', section);
  const minutes = $('[data-count]', section);
  const card = $('[data-ask-card]', section);
  const dot = $('[data-dot]', section);
  const total = Number(minutes.textContent);
  let run = 0;
  const count = (from, to, ms) => {
    const id = ++run;
    const start = performance.now();
    const step = (now) => {
      if (id !== run) return;
      const k = span(now, start, start + ms);
      minutes.textContent = Math.round(mix(from, to, easeOut(k, 3)));
      if (k < 1) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  };
  const reset = () => {
    section.classList.remove('solved');
    $$('.picked', section).forEach((option) => option.classList.remove('picked'));
    dot.className = 'dot d-need';
    run++;
    minutes.textContent = total;
  };
  let lit = 0;
  let counted = false;
  frames.push(() => {
    if (!near(section)) { if (section.classList.contains('solved')) reset(); return; }
    const start = words[0].getBoundingClientRect().top;
    const end = words.at(-1).getBoundingClientRect().bottom;
    const read = clamp((innerHeight * 0.8 - start) / (end - start + innerHeight * 0.3));
    const n = reduced ? words.length : Math.round(read * words.length);
    if (n !== lit) { words.forEach((word, i) => word.classList.toggle('on', i < n)); lit = n; }
    if (!counted && !reduced && minutes.classList.contains('on')) { counted = true; count(0, total, 1500); }
    card.classList.toggle('in', n >= words.length - 1);
  });
  $$('[data-opt]', section).forEach((option) => option.addEventListener('click', () => {
    if (section.classList.contains('solved')) return;
    option.classList.add('picked');
    section.classList.add('solved');
    dot.className = 'dot d-work';
    count(total, 0, 900);
    const tile = tileOf('claude');
    tile.vs += 3;
    tile.vr += 900;
  }));
}

// a pergunta fica aberta no celular e no computador até alguém responder
function initFan(section) {
  const ASKED = 4.8;
  const ANSWERED = 5.5;
  const fan = $('.fan', section);
  const phone = $('[data-phone]', section);
  const desk = $('[data-desk]', section);
  const videos = [phone, desk];
  let state = 'idle';
  let timer;
  const begin = () => {
    state = 'intro';
    section.classList.remove('is-waiting', 'answered');
    desk.pause();
    desk.currentTime = ASKED;
    phone.currentTime = 0;
    play(phone);
  };
  const answer = () => {
    if (state !== 'waiting') return;
    clearTimeout(timer);
    state = 'answered';
    section.classList.replace('is-waiting', 'answered');
    videos.forEach((video) => { video.currentTime = ANSWERED; play(video); });
  };
  const wait = () => {
    state = 'waiting';
    videos.forEach((video) => video.pause());
    section.classList.add('is-waiting');
    if (!reduced) timer = setTimeout(answer, 9000);
  };
  phone.addEventListener('timeupdate', () => { if (state === 'intro' && phone.currentTime >= ASKED) wait(); });
  phone.addEventListener('ended', () => { state = 'idle'; if (!reduced) timer = setTimeout(begin, 3200); });
  $('[data-answer]', section).addEventListener('click', answer);
  if (reduced) {
    videos.forEach((video) => { video.currentTime = ASKED; });
    wait();
  } else {
    whenSeen(fan, (visible) => {
      clearTimeout(timer);
      if (!visible) videos.forEach((video) => video.pause());
      else if (state === 'idle') begin();
      else if (state === 'waiting') wait();
      else if (state === 'intro') play(phone);
      else videos.forEach(play);
    }, { threshold: 0.3 });
  }
  let open = 0;
  frames.push((dt) => {
    const r = near(fan, 300);
    if (!r) return;
    const goal = smooth(span(r.top / innerHeight, 1.02, 0.28));
    open = reduced ? 1 : open + (goal - open) * follow(dt, 9);
    fan.style.setProperty('--f', open.toFixed(4));
  });
}

function initTen(section) {
  const pin = $('.ten-pin', section);
  const grid = $('.ten-grid', section);
  const rows = $$('.row', section);
  const label = Object.fromEntries(rows.map((row) => [row.dataset.state, $('.row-st>span', row).textContent]));
  rows.forEach((row, i) => {
    const side = i % 2 ? 1 : -1;
    setVars(row, { '--fx': `${side * (130 + i * 14)}px`, '--fy': `${(i % 3 - 1) * 70}px`, '--fr': `${side * (7 + i)}deg` });
  });
  frames.push(() => {
    const r = near(section);
    if (!r) return;
    const progress = unpinned(pin) ? 1 : pinned(r, pin.offsetHeight);
    const shown = 1 + Math.floor(span(progress, 0.1, 0.8) * (rows.length - 0.01));
    grid.classList.toggle('many', progress > 0.09);
    rows.forEach((row, i) => row.classList.toggle('in', i < shown));
  });
  if (reduced) return;
  const flip = () => {
    const pool = rows.filter((row) => row.classList.contains('in') && row.dataset.state !== 'need');
    const row = pool[Math.floor(Math.random() * pool.length)];
    if (!row) return;
    const state = row.dataset.state === 'work' ? 'done' : 'work';
    const status = $('.row-st', row);
    row.dataset.state = state;
    $('.dot', status).className = `dot d-${state}`;
    $('span', status).textContent = label[state];
    replay(status, 'swap');
  };
  let timer;
  whenSeen(section, (visible) => { clearInterval(timer); if (visible) timer = setInterval(flip, 1300); });
}

function initStack(section) {
  const cards = $$('.card', section);
  frames.push(() => {
    if (!near(section)) return;
    const loose = unpinned(cards[0]);
    const tops = cards.map((card) => card.getBoundingClientRect().top);
    cards.forEach((card, i) => {
      const covered = !loose && i + 1 < cards.length ? span(tops[i + 1] / innerHeight, 0.92, 0.18) : 0;
      card.style.setProperty('--s', covered.toFixed(3));
    });
  });
}

function initFleet(section) {
  const track = $('.fleet-run', section);
  const pin = $('.fleet-pin', section);
  const board = $('[data-tl]', section);
  const send = $('.tl-send', board);
  const got = $('.tl-got', board);
  const back = $('.tl-back', board);
  const arrivals = $$('[data-in]', board);
  const link = $('.tl-link', board);
  const [there, here] = [$('[data-p1]', board), $('[data-p2]', board)];
  const [thereDot, hereDot] = [$('[data-k1]', board), $('[data-k2]', board)];
  const typed = $('[data-type]', board);
  const text = typed.textContent;

  const box = (el) => ({ l: el.offsetLeft, t: el.offsetTop, r: el.offsetLeft + el.offsetWidth, b: el.offsetTop + el.offsetHeight });
  const draw = () => {
    const [s, g, b] = [send, got, back].map(box);
    const bend = 18;
    const y = (g.t + g.b) / 2;
    let go;
    let answer;
    if (wide.matches) {
      const x = s.l + 54;
      const up = b.l + 40;
      go = `M${x} ${s.b}V${y - bend}Q${x} ${y} ${x + bend} ${y}H${g.l}`;
      answer = up > g.r + bend ? `M${g.r} ${y}H${up - bend}Q${up} ${y} ${up} ${y - bend}V${b.b}` : `M${up} ${g.t}V${b.b}`;
    } else {
      const x = Math.min(link.offsetLeft + link.offsetWidth / 2, g.r - 40);
      go = `M${x} ${s.b}V${g.t}`;
      answer = `M${x} ${g.b}V${b.t}`;
    }
    there.setAttribute('d', go);
    here.setAttribute('d', answer);
    thereDot.style.offsetPath = `path("${go}")`;
    hereDot.style.offsetPath = `path("${answer}")`;
  };
  const sizes = new ResizeObserver(draw);
  [board, send].forEach((el) => sizes.observe(el));

  let progress = 0;
  frames.push((dt) => {
    const r = near(track, 60);
    if (!r) return;
    const goal = span(r.top, innerHeight * 0.35, pin.offsetHeight - r.height);
    progress = unpinned(pin) ? 1 : progress + (goal - progress) * follow(dt, 10);
    const length = Math.round(span(progress, 0.05, 0.27) * text.length);
    if (typed.textContent.length !== length) typed.textContent = text.slice(0, length);
    section.classList.toggle('sent', progress > 0.3);

    // o recado é escrito grande no centro e depois encaixa na faixa da máquina dele
    const dock = smooth(span(progress, 0.3, 0.44));
    const apart = 1 - dock;
    const dx = board.offsetWidth / 2 - (send.offsetLeft + send.offsetWidth / 2);
    const dy = (board.offsetHeight / 2 - (send.offsetTop + send.offsetHeight / 2)) * (wide.matches ? 1 : 0.6);
    const big = wide.matches ? Math.min(1.62, (board.offsetHeight / send.offsetHeight) * 0.86) : 1;
    send.style.transform = `translate(${dx * apart}px,${dy * apart}px) rotate(${-3.4 * apart}deg) scale(${mix(1, big, apart)})`;
    board.style.setProperty('--k', dock.toFixed(3));

    there.style.strokeDashoffset = 1 - span(progress, 0.43, 0.54);
    thereDot.classList.toggle('run', progress > 0.54 && progress < 0.7);
    here.style.strokeDashoffset = 1 - span(progress, 0.72, 0.83);
    hereDot.classList.toggle('run', progress > 0.83);
    arrivals.forEach((card) => card.classList.toggle('in', progress > Number(card.dataset.in)));
  });
}

// a seta do botão pousa no nome da conta que assume; sem clique, a troca acontece sozinha uma vez
function initBaton(section) {
  const button = $('[data-pass]', section);
  const arrow = $('.pass-arrow', section);
  const name = $('.track-free .track-name', section);
  let timer;
  let touched = false;
  // medido pelo layout: depois da troca a caixa na tela já vem deslocada
  const place = (el) => {
    let [x, y] = [el.offsetWidth / 2, el.offsetHeight / 2];
    for (let at = el; at; at = at.offsetParent) { x += at.offsetLeft; y += at.offsetTop; }
    return { x, y };
  };
  new ResizeObserver(() => {
    const from = place(arrow);
    const to = place(name);
    setVars(section, { '--ax': `${to.x - name.offsetWidth / 2 + 14 - from.x}px`, '--ay': `${to.y - from.y - 8}px` });
  }).observe(button);
  button.addEventListener('click', () => { touched = true; clearTimeout(timer); });
  if (reduced) return;
  whenSeen(button, (visible) => {
    clearTimeout(timer);
    if (visible && !touched) timer = setTimeout(() => button.click(), 2200);
  }, { threshold: 1, rootMargin: '-12% 0px' });
}

function initWords() {
  const headings = $$('[data-words]');
  headings.forEach((heading) => splitWords(heading));
  onceSeen(headings, (heading) => heading.classList.add('in'), { threshold: 0.25, rootMargin: '0px 0px -8% 0px' });
}

function initRise() {
  $$('[data-rise]').forEach((group) => [...group.children].forEach((el, i) => el.style.setProperty('--i', i % 3)));
  onceSeen($$('[data-rise]>*'), (el) => {
    el.classList.add('in');
    setTimeout(() => el.classList.add('set'), 420);
    setTimeout(() => el.classList.remove('set'), 2120);
  }, { threshold: 0.3 });
}

function initPointerPlay() {
  if (!finePointer || reduced) return;
  const within = (el, e) => {
    const r = el.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top, u: (e.clientX - r.left) / r.width, v: (e.clientY - r.top) / r.height };
  };
  const onPointer = (el, move, leave) => { el.addEventListener('pointermove', move); el.addEventListener('pointerleave', leave); };
  const clearVars = (el, ...names) => names.forEach((name) => el.style.removeProperty(name));

  $$('.btn').forEach((button) => onPointer(button, (e) => {
    const { u, v } = within(button, e);
    button.classList.add('pull');
    setVars(button, { '--mx': `${(u - 0.5) * 16}px`, '--my': `${(v - 0.5) * 14}px` });
  }, () => {
    button.classList.remove('pull');
    clearVars(button, '--mx', '--my');
  }));

  $$('[data-tilt]').forEach((el) => onPointer(el, (e) => {
    const { u, v } = within(el, e);
    el.classList.add('live');
    setVars(el, { '--rx': `${(0.5 - v) * 11}deg`, '--ry': `${(u - 0.5) * 14}deg` });
  }, () => {
    el.classList.remove('live');
    clearVars(el, '--rx', '--ry');
  }));

  $$('[data-spot]').forEach((group) => {
    const items = $$('li,.clip,.dl', group);
    onPointer(group, (e) => {
      const spots = items.map((item) => within(item, e));
      items.forEach((item, i) => setVars(item, { '--x': `${spots[i].x}px`, '--y': `${spots[i].y}px` }));
    }, () => items.forEach((item) => clearVars(item, '--x', '--y')));
  });

  $$('[data-dock]').forEach((dock) => {
    const items = [...dock.children];
    onPointer(dock, (e) => {
      const r = dock.getBoundingClientRect();
      dock.classList.add('on');
      // medido pelo layout: a caixa na tela já vem aumentada e o ícone tremeria
      const pulls = items.map((item) => {
        const x = item.offsetLeft + item.offsetWidth / 2 + r.left - dock.offsetLeft;
        const y = item.offsetTop + item.offsetHeight / 2 + r.top - dock.offsetTop;
        return Math.exp(-((e.clientX - x) ** 2 + (e.clientY - y) ** 2) / 9800);
      });
      items.forEach((item, i) => item.style.setProperty('--m', pulls[i].toFixed(3)));
    }, () => {
      dock.classList.remove('on');
      items.forEach((item) => clearVars(item, '--m'));
    });
  });

  $$('[data-zoom]').forEach((frame) => {
    const img = $('img', frame);
    onPointer(frame, (e) => {
      const { u, v } = within(frame, e);
      frame.classList.add('zoom');
      img.style.transformOrigin = `${u * 100}% ${v * 100}%`;
      img.style.transform = 'scale(2.1)';
    }, () => {
      frame.classList.remove('zoom');
      img.style.transform = '';
    });
  });

  $$('[data-hop]').forEach((item) => $$('strong,code', item).forEach((label) => label.addEventListener('pointerenter', () => {
    const tile = tileOf(item.dataset.hop);
    if (tile.landed) hop(tile, 900);
  })));
}

function slidingPill(box, name) {
  const pill = document.createElement('i');
  pill.className = name;
  pill.setAttribute('aria-hidden', 'true');
  box.prepend(pill);
  return (target) => {
    pill.style.opacity = target ? 1 : 0;
    if (!target) return;
    pill.style.width = `${target.offsetWidth}px`;
    pill.style.transform = `translateX(${target.offsetLeft}px)`;
  };
}

function initNavPill() {
  const box = $('[data-pill]');
  const links = $$('a', box);
  const sections = links.map((link) => $(link.getAttribute('href')));
  const moveTo = slidingPill(box, 'nav-pill');
  let here;
  links.forEach((link) => link.addEventListener('pointerenter', () => moveTo(link)));
  box.addEventListener('pointerleave', () => moveTo(here));
  new ResizeObserver(() => moveTo(here)).observe(box);
  addEventListener('scroll', () => {
    const line = innerHeight * 0.4;
    const at = sections.findLastIndex((section) => {
      const r = section.getBoundingClientRect();
      return r.top < line && r.bottom > line;
    });
    if (links[at] === here) return;
    here = links[at];
    links.forEach((link) => link.classList.toggle('here', link === here));
    if (!box.matches(':hover')) moveTo(here);
  }, { passive: true });
}

function initTabsPill() {
  $$('.install-tabs').forEach((box) => {
    const moveTo = slidingPill(box, 'tab-pill');
    const place = () => moveTo($('[aria-selected=true]', box));
    new MutationObserver(place).observe(box, { subtree: true, attributeFilter: ['aria-selected'] });
    new ResizeObserver(place).observe(box);
  });
}

function initSteps(section) {
  const list = $('.steps', section);
  const steps = [...list.children];
  frames.push(() => {
    const r = near(list);
    if (!r) return;
    const t = reduced ? 1 : span(r.top / innerHeight, 0.82, 0.4);
    list.style.setProperty('--t', t.toFixed(3));
    steps.forEach((step, i) => step.classList.toggle('on', t >= i / (steps.length - 1) - 0.02));
  });
}

// acende antes da última peça e só apaga quando todas saem: uma peça quicando não pisca a luz
function initClosing(section) {
  const list = $('.bays', section);
  const bays = [...list.children];
  new MutationObserver(() => {
    const landed = bays.filter((bay) => bay.classList.contains('landed')).length;
    section.classList.toggle('lit', landed >= (section.classList.contains('lit') ? 1 : bays.length - 1));
  }).observe(list, { subtree: true, attributeFilter: ['class'] });
}

// o vídeo abre no rascunho pronto e encurta o trecho em que a conversa fica vazia
function initDraftVideo(video) {
  const open = () => { video.currentTime = 4; };
  // parado, a capa já mostra o rascunho
  if (!reduced) { if (video.readyState) open(); else video.addEventListener('loadedmetadata', open, { once: true }); }
  video.addEventListener('timeupdate', () => { if (video.currentTime > 1.5 && video.currentTime < 2.3) video.currentTime = 2.35; });
}

// uma parte quebrada para sozinha, e a página mostra tudo em vez de esperar por ela
const safe = (name, fn) => {
  try { fn(); return true; } catch (e) {
    console.error(`${name} falhou`, e);
    document.documentElement.classList.remove('js');
    return false;
  }
};
const each = (selector, fn) => $$(selector).forEach((el) => safe(selector, () => fn(el)));

window.motionReady = true;
safe('tiles', initTiles);
safe('hero', initHero);
safe('words', initWords);
safe('rise', initRise);
safe('pointer', initPointerPlay);
safe('nav', initNavPill);
safe('tabs', initTabsPill);
each('[data-pain]', initPain);
each('[data-fan]', initFan);
each('[data-ten]', initTen);
each('[data-stack]', initStack);
each('[data-fleet]', initFleet);
each('[data-baton]', initBaton);
each('[data-steps]', initSteps);
each('[data-closing]', initClosing);
each('[data-wa]', initDraftVideo);
each('.dl', (card) => card.addEventListener('click', () => replay(card, 'going')));

let last = performance.now();
requestAnimationFrame(function tick(now) {
  const dt = clamp((now - last) / 1000, 0.001, 1 / 30);
  last = now;
  for (const frame of [...frames]) if (!safe('cena', () => frame(dt, now / 1000))) frames.splice(frames.indexOf(frame), 1);
  requestAnimationFrame(tick);
});
