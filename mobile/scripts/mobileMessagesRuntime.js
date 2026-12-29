const PLACEHOLDER = /\{([A-Za-z0-9_]+)\}/g;

/**
 * Monta um Proxy compatível com a API do Paraglide (`import * as m`, `import { m }`, `m[key]`,
 * `m.chave(inputs, { locale })`) carregando e parseando apenas o idioma pedido.
 */
function createMobileMessages({ getLocale, loadLocale }) {
  const loaded = { pt: null, en: null };
  const fnCache = new Map();

  function dictFor(locale) {
    const key = locale === 'pt' ? 'pt' : 'en';
    let dict = loaded[key];
    if (!dict) {
      dict = JSON.parse(loadLocale(key));
      loaded[key] = dict;
    }
    return dict;
  }

  function hasKey(dict, prop) {
    return Object.prototype.hasOwnProperty.call(dict, prop);
  }

  function messageFn(key) {
    let fn = fnCache.get(key);
    if (fn) return fn;
    fn = (inputs, options) => {
      const locale = options?.locale ?? getLocale();
      const template = dictFor(locale)[key];
      if (template === undefined) return '';
      if (!template.includes('{')) return template;
      return template.replace(PLACEHOLDER, (_, name) => String(inputs?.[name]));
    };
    fnCache.set(key, fn);
    return fn;
  }

  const proxy = new Proxy(
    {},
    {
      get(_target, prop) {
        if (prop === '__esModule') return true;
        if (prop === 'm' || prop === 'default') return proxy;
        if (typeof prop !== 'string') return undefined;
        if (!hasKey(dictFor(getLocale()), prop)) return undefined;
        return messageFn(prop);
      },
      has(_target, prop) {
        if (prop === '__esModule' || prop === 'm' || prop === 'default') return true;
        if (typeof prop !== 'string') return false;
        return hasKey(dictFor(getLocale()), prop);
      },
      ownKeys() {
        return Object.keys(dictFor(getLocale()));
      },
      getOwnPropertyDescriptor(_target, prop) {
        if (prop === '__esModule') return { enumerable: false, configurable: true, value: true };
        if (typeof prop === 'string' && hasKey(dictFor(getLocale()), prop)) {
          return { enumerable: true, configurable: true, value: messageFn(prop) };
        }
        return undefined;
      },
    },
  );

  return proxy;
}

module.exports = { createMobileMessages };
