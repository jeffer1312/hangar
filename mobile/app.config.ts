import type { ConfigContext, ExpoConfig } from 'expo/config';

// O google-services.json não entra no git: o EAS entrega o caminho pela variável de ambiente.
// HANGAR_DEV_CLIENT=1: o app de desenvolvimento do emulador, instalado ao lado do normal e lendo o JS do Metro.
// A extensão do Compartilhar no iOS precisa de App Group e de um segundo App ID. O IPA do SideStore não tem assinatura
// para isso e mostraria um Hangar que não recebe nada: só o perfil da App Store (eas.json) define HANGAR_IOS_SHARE.
const shareIntoApp = (): NonNullable<ExpoConfig['plugins']> => {
  const ios = process.env.HANGAR_IOS_SHARE === '1';
  return [
    './plugins/withShareIntents',
    ...(ios ? ['./plugins/withShareExtensionName'] : []),
    ['expo-sharing', {
      ios: {
        enabled: ios,
        appGroupId: 'group.com.hangar.mobile',
        activationRule: {
          supportsText: true, supportsWebUrlWithMaxCount: 1, supportsImageWithMaxCount: 20,
          supportsMovieWithMaxCount: 20, supportsFileWithMaxCount: 20,
        },
      },
      android: { enabled: true, singleShareMimeTypes: ['*/*'], multipleShareMimeTypes: ['*/*'] },
    }],
  ];
};

export default ({ config }: ConfigContext): ExpoConfig => {
  const dev = process.env.HANGAR_DEV_CLIENT === '1';
  return {
    ...config,
    ...(dev ? { name: 'Hangar Dev' } : {}),
    plugins: [...(config.plugins ?? []), ...shareIntoApp()],
    // Fica gravado no binário, e é por ele que a tela sabe se mostra o botão (src/features/connect/appleLogin.ts).
    ios: { ...config.ios, ...(process.env.HANGAR_IOS_APPLE === '1' ? { usesAppleSignIn: true } : {}) },
    android: {
      ...config.android,
      ...(dev ? { package: 'com.hangar.mobile.dev' } : {}),
      googleServicesFile: process.env.GOOGLE_SERVICES_JSON ?? config.android?.googleServicesFile,
    },
  } as ExpoConfig;
};
