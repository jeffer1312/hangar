import settingsJson from '@hangar/core/src/settings-pages.json';
import { describe, expect, it } from 'vitest';
import { MOBILE_ONLY_PAGES, SETTINGS_AREAS, resolveGlyph } from './settingsPages';

// O papel do teste de paridade do desktop (page_seal.rs): todo ícone e área da tabela existem no celular.
describe('settings-pages.json no celular', () => {
  it.each(Object.entries({ ...settingsJson.pages, ...MOBILE_ONLY_PAGES }))('%s tem área e símbolo que existem', (_id, page) => {
    expect(Object.keys(SETTINGS_AREAS)).toContain(page.area);
    expect(resolveGlyph(page.icon)).not.toBeNull();
  });
});
