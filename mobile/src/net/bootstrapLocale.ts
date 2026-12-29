import { overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';
import { getLocales } from 'expo-localization';
import { prefs } from '../stores/prefs';

/** Define o idioma antes de carregar stores/core para o dicionário do idioma inativo não ser parseado no boot. */
export function bootstrapLocale(): void {
  overwriteGetLocale(() => {
    const chosen = prefs.getString('aparencia.idioma');
    if (chosen === 'pt' || chosen === 'en') return chosen;
    return getLocales()[0]?.languageCode === 'pt' ? 'pt' : 'en';
  });
}
