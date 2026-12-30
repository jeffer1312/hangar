const PLACEHOLDER = /\{([A-Za-z0-9_]+)\}/g;

/**
 * Monta um Proxy compatível com a API do Paraglide (`import * as m`, `import { m }`, `m[key]`,
 * `m.chave(inputs, { locale })`) mantendo apenas um idioma parseado na RAM por vez.
 */
function createMobileMessages({ getLocale, loadLocale }) {
  let cachedLocale = null;
  let cachedDict = null;
  const fnCache = new Map();

  function dictFor(locale) {
    const key = locale === 'pt' ? 'pt' : 'en';
    if (cachedLocale === key && cachedDict) return cachedDict;
    cachedDict = Object.setPrototypeOf(JSON.parse(loadLocale(key)), null);
    cachedLocale = key;
    return cachedDict;
  }

  function hasKey(dict, prop) {
    return Object.prototype.hasOwnProperty.call(dict, prop);
  }

  function messageFn(key) {
    let fn = fnCache.get(key);
    if (fn) return fn;
    fn = (inputs, options) => {
      const locale = options?.locale ?? getLocale();
      const dict = dictFor(locale);
      const template = hasKey(dict, key) ? dict[key] : undefined;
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
        if (prop === 'then' || typeof prop !== 'string') return undefined;
        // Os dois idiomas têm as mesmas chaves: achou no dicionário já carregado, o idioma só importa ao chamar.
        if (cachedDict && hasKey(cachedDict, prop)) return messageFn(prop);
        if (!hasKey(dictFor(getLocale()), prop)) return undefined;
        return messageFn(prop);
      },
      has(_target, prop) {
        if (prop === '__esModule' || prop === 'm' || prop === 'default') return true;
        if (prop === 'then' || typeof prop !== 'string') return false;
        return hasKey(dictFor(getLocale()), prop);
      },
      ownKeys() {
        return Object.keys(dictFor(getLocale()));
      },
      getOwnPropertyDescriptor(_target, prop) {
        if (prop === '__esModule') return { enumerable: false, configurable: true, value: true };
        if (prop === 'm' || prop === 'default') return { enumerable: prop === 'm', configurable: true, value: proxy };
        if (prop !== 'then' && typeof prop === 'string' && hasKey(dictFor(getLocale()), prop)) {
          return { enumerable: true, configurable: true, value: messageFn(prop) };
        }
        return undefined;
      },
    },
  );

  return proxy;
}

module.exports = { createMobileMessages };
