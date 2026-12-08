import type { ConfigContext, ExpoConfig } from 'expo/config';

// O google-services.json não entra no git: o EAS entrega o caminho pela variável de ambiente.
// HANGAR_DEV_CLIENT=1: o app de desenvolvimento do emulador, instalado ao lado do normal e lendo o JS do Metro.
export default ({ config }: ConfigContext): ExpoConfig => {
  const dev = process.env.HANGAR_DEV_CLIENT === '1';
  return {
    ...config,
    ...(dev ? { name: 'Hangar Dev' } : {}),
    android: {
      ...config.android,
      ...(dev ? { package: 'com.hangar.mobile.dev' } : {}),
      googleServicesFile: process.env.GOOGLE_SERVICES_JSON ?? config.android?.googleServicesFile,
    },
  } as ExpoConfig;
};
