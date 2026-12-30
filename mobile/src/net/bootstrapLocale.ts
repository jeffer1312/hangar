import { overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';
import { getLocales } from 'expo-localization';
import { AppState } from 'react-native';
import { prefs } from '../stores/prefs';

let deviceLocale: 'pt' | 'en' | null = null;

/** Escolha manual vence o idioma do aparelho, que fica guardado: a consulta nativa é síncrona e todo texto passa por aqui. */
export function resolveLocale(chosen: string | undefined): 'pt' | 'en' {
  if (chosen === 'pt' || chosen === 'en') return chosen;
  deviceLocale ??= getLocales()[0]?.languageCode === 'pt' ? 'pt' : 'en';
  return deviceLocale;
}

/** Define o idioma antes de carregar stores/core para o dicionário do idioma inativo não ser parseado no boot. */
export function bootstrapLocale(): void {
  // Registrado antes das telas: quem redesenha na volta ao primeiro plano já lê o idioma novo do sistema.
  AppState.addEventListener('change', (state) => { if (state === 'active') deviceLocale = null; });
  overwriteGetLocale(() => resolveLocale(prefs.getString('aparencia.idioma')));
}
