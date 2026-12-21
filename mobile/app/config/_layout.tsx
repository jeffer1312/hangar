import { Stack, useRouter } from 'expo-router';
import { HeaderBack, useGlassHeader } from '../../src/ui/glassHeader';
import * as m from '@hangar/core/src/paraglide/messages';

// Voz mantém o título na barra durante a rolagem; o voltar leva o nome da página anterior.
export default function ConfigLayout() {
  const router = useRouter();
  const glass = useGlassHeader();
  return (
    <Stack screenOptions={({ route, navigation }) => ({
      ...glass,
      headerBackButtonDisplayMode: 'default',
      // A raiz da pilha não ganha "voltar" sozinha, e páginas como o Status abrem direto de fora, já como raiz.
      ...(navigation.getState().routes[0]?.key === route.key ? { headerLeft: () => <HeaderBack onPress={() => router.back()} /> } : {}),
    })}>
      <Stack.Screen name="index" options={{ title: m.config_modal_titulo() }} />
      <Stack.Screen name="group/[id]" />
      <Stack.Screen name="resource-catalog" options={{ title: m.native_settings_page_resource_catalog() }} />
      <Stack.Screen name="limit-switch" options={{ title: m.settings_limit_switch() }} />
      <Stack.Screen name="company" options={{ title: m.native_settings_page_company() }} />
      <Stack.Screen name="webhooks" options={{ title: m.native_settings_page_webhooks() }} />
      <Stack.Screen name="voice" options={{ title: m.native_settings_page_voice() }} />
      <Stack.Screen name="api-keys" options={{ title: m.api_keys_title() }} />
      <Stack.Screen name="cofre" options={{ title: m.vault_app_title() }} />
      <Stack.Screen name="beta" options={{ title: m.native_settings_page_beta() }} />
    </Stack>
  );
}
