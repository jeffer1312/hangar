// Cópia congelada da página para a comparação em HTML: devolve JSON com o HTML sem script, a árvore compacta de cada
// elemento do corpo e o tamanho da janela. Só o clone é alterado: a página da pessoa fica como estava.
(async () => {
  const DEADLINE = Date.now() + __DEADLINE_MS__;
  const BUDGET = 8 * 1024 * 1024;
  const SKIP = new Set(['SCRIPT', 'NOSCRIPT', 'TEMPLATE', 'STYLE', 'LINK', 'META', 'BASE', 'TITLE']);
  const STYLE_PROPS = ['color', 'background-color', 'font-size', 'font-weight', 'display', 'visibility', 'border-color', 'opacity'];
  const CREDENTIAL = /^(current-password|new-password|one-time-code|cc-)/;
  // Campo cujo nome ou id sugere segredo sai vazio, mesmo sem type=password (botão de mostrar senha, chave de API).
  const SECRET_NAME = /token|secret|senha|passw|api.?key|apikey|csrf|auth|cvv|card/i;
  const secretField = (el) => el.type === 'password' || el.type === 'hidden' || CREDENTIAL.test(el.autocomplete || '')
    || SECRET_NAME.test(el.name || '') || SECRET_NAME.test(el.id || '');
  const hash = (s) => { let h = 0x811c9dc5; for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); } return (h >>> 0).toString(16); };
  const live = document.documentElement;
  const copy = live.cloneNode(true);

  // Mesma ordem de documento nos dois: o par (vivo, cópia) de cada elemento.
  const pairs = [];
  const walk = (a, b) => {
    pairs.push([a, b]);
    const ka = a.children, kb = b.children;
    for (let i = 0; i < ka.length && i < kb.length; i++) walk(ka[i], kb[i]);
  };
  walk(live, copy);
  const twin = new Map(pairs);

  // Árvore e marcação, só dentro do corpo.
  let n = 0;
  // Abaixo disso o texto entra no nó de cima: a árvore chega ao servidor sem estourar o limite de profundidade do JSON.
  const MAX_DEPTH = 48;
  const node = (a, b, depth) => {
    if (SKIP.has(a.tagName)) return null;
    const id = n++;
    b.setAttribute('data-hv', String(id));
    const cs = getComputedStyle(a);
    const deepest = depth >= MAX_DEPTH;
    const own = deepest ? a.textContent : [...a.childNodes].filter((c) => c.nodeType === 3).map((c) => c.textContent).join(' ');
    const text = (own || '').replace(/\s+/g, ' ').trim().slice(0, 200);
    const kids = [];
    const ka = a.children, kb = b.children;
    for (let i = 0; !deepest && i < ka.length && i < kb.length; i++) { const k = node(ka[i], kb[i], depth + 1); if (k) kids.push(k); }
    return { n: id, tag: a.tagName.toLowerCase(), id: a.id || '', cls: typeof a.className === 'string' ? a.className : '', text,
      style: hash(STYLE_PROPS.map((p) => cs.getPropertyValue(p)).join('|')), kids };
  };
  const tree = document.body && twin.get(document.body) ? node(document.body, twin.get(document.body), 0) : null;

  // Campos: o valor digitado vai ao atributo, menos senha e credencial.
  for (const [a, b] of pairs) {
    if (a instanceof HTMLInputElement) {
      const secret = secretField(a);
      if (a.type === 'checkbox' || a.type === 'radio') { if (a.checked) b.setAttribute('checked', ''); else b.removeAttribute('checked'); }
      else if (secret) b.removeAttribute('value');
      else b.setAttribute('value', a.value);
    } else if (a instanceof HTMLTextAreaElement) {
      b.textContent = secretField(a) ? '' : a.value;
    } else if (a instanceof HTMLSelectElement) {
      [...b.options].forEach((o, i) => { if (a.options[i] && a.options[i].selected) o.setAttribute('selected', ''); else o.removeAttribute('selected'); });
    } else if (a instanceof HTMLCanvasElement) {
      const img = document.createElement('img');
      try { img.src = a.toDataURL(); } catch (_) { /* canvas de outra origem: fica vazio */ }
      for (const at of b.attributes) if (at.name !== 'width' && at.name !== 'height') img.setAttribute(at.name, at.value);
      img.style.width = a.getBoundingClientRect().width + 'px';
      img.style.height = a.getBoundingClientRect().height + 'px';
      b.replaceWith(img);
    }
    // Raiz de sombra aberta vai junto como template declarativo.
    if (a.shadowRoot && a.shadowRoot.mode === 'open') {
      const t = document.createElement('template');
      t.setAttribute('shadowrootmode', 'open');
      t.innerHTML = a.shadowRoot.innerHTML;
      b.prepend(t);
    }
  }

  // Folhas: o que o navegador aplicou (inclusive regras de insertRule), com url() absoluto pela folha de origem.
  const absolute = (css, base) => css.replace(/url\(\s*(['"]?)([^'")]+)\1\s*\)/g, (m, q, u) => {
    if (/^(data:|blob:|#)/i.test(u)) return m;
    try { return 'url("' + new URL(u, base).href + '")'; } catch (_) { return m; }
  });
  const rulesOf = (sheet) => { try { return [...sheet.cssRules].map((r) => r.cssText).join('\n'); } catch (_) { return null; } };
  for (const sheet of document.styleSheets) {
    const owner = sheet.ownerNode && twin.get(sheet.ownerNode);
    if (!owner) continue;
    const css = rulesOf(sheet);
    if (css === null) continue;
    const st = document.createElement('style');
    if (sheet.media && sheet.media.mediaText) st.setAttribute('media', sheet.media.mediaText);
    st.textContent = absolute(css, sheet.href || document.baseURI);
    owner.replaceWith(st);
  }
  const head = copy.querySelector('head') || copy.insertBefore(document.createElement('head'), copy.firstChild);
  for (const sheet of document.adoptedStyleSheets || []) {
    const css = rulesOf(sheet);
    if (css) { const st = document.createElement('style'); st.textContent = absolute(css, document.baseURI); head.appendChild(st); }
  }

  // Nada da página roda nem navega na cópia: sem script, sem on*, sem javascript: em atributo, sem meta refresh, sem
  // iframe, sem o estilo de congelamento do print. Vale também dentro de <template> (raiz de sombra declarativa).
  const URL_ATTRS = ['href', 'src', 'action', 'formaction', 'xlink:href', 'data', 'srcdoc', 'poster', 'background'];
  const clean = (root) => {
    root.querySelectorAll('script, iframe, frame, object, embed, meta[http-equiv], #hangar-visual-freeze').forEach((el) => el.remove());
    root.querySelectorAll('*').forEach((el) => {
      for (const at of [...el.attributes]) {
        const name = at.name.toLowerCase();
        if (name.startsWith('on')) { el.removeAttribute(at.name); continue; }
        if (URL_ATTRS.includes(name) && /^[\s\u0000-\u001f]*(javascript|vbscript|data:text\/html)/i.test(at.value.replace(/[\s\u0000-\u001f]/g, ''))) el.removeAttribute(at.name);
      }
      if (el.tagName === 'TEMPLATE') clean(el.content);
    });
  };
  clean(copy);
  copy.querySelectorAll('base[target]').forEach((el) => el.removeAttribute('target'));
  if (!copy.querySelector('base')) { const base = document.createElement('base'); base.href = location.href; head.prepend(base); }

  // Imagens e fontes da mesma origem viram data: até o teto, enquanto houver tempo.
  let spent = 0;
  const cache = new Map();
  const inline = async (u) => {
    if (Date.now() > DEADLINE || spent > BUDGET) return null;
    let url;
    try { url = new URL(u, document.baseURI); } catch (_) { return null; }
    if (url.origin !== location.origin) return null;
    if (cache.has(url.href)) return cache.get(url.href);
    const job = (async () => {
      try {
        const left = DEADLINE - Date.now();
        const res = await Promise.race([fetch(url.href, { credentials: 'same-origin' }), new Promise((r) => setTimeout(() => r(null), left))]);
        if (!res || !res.ok) return null;
        const blob = await res.blob();
        if (spent + blob.size > BUDGET) return null;
        spent += blob.size;
        return await new Promise((r) => { const f = new FileReader(); f.onload = () => r(f.result); f.onerror = () => r(null); f.readAsDataURL(blob); });
      } catch (_) { return null; }
    })();
    cache.set(url.href, job);
    return job;
  };
  await Promise.all([...copy.querySelectorAll('img[src]')].map(async (img) => {
    const data = await inline(img.getAttribute('src'));
    if (data) { img.setAttribute('src', data); img.removeAttribute('srcset'); img.removeAttribute('loading'); }
  }));
  for (const st of copy.querySelectorAll('style')) {
    const found = [...st.textContent.matchAll(/url\("([^"]+)"\)/g)].map((m) => m[1]);
    const done = await Promise.all(found.map(async (u) => [u, await inline(u)]));
    for (const [u, data] of done) if (data) st.textContent = st.textContent.split('url("' + u + '")').join('url("' + data + '")');
  }

  const html = '<!doctype html>' + copy.outerHTML;
  if (html.length > BUDGET + 1024 * 1024) return JSON.stringify({ error: 'html_too_big', bytes: html.length });
  return JSON.stringify({ html, tree, vw: innerWidth, vh: innerHeight });
})()
