import { useUnistyles } from 'react-native-unistyles';
import { Stack, useRouter } from 'expo-router';
import { DEVICE_PAGES, SERVER_PAGES } from '../../src/features/config/settingsCatalog';
import { HeaderBack, useGlassHeader } from '../../src/ui/glassHeader';
import * as m from '@hangar/core/src/paraglide/messages';

const CONFIG = '/config/';
// Pasta sem `_layout` próprio: a rota da pilha é a do arquivo `index` dela.
const FOLDERS = new Set(['atualizacoes', 'manual']);
const PAGES = [...DEVICE_PAGES, ...SERVER_PAGES]
  .filter((page) => page.route.startsWith(CONFIG))
  .map((page) => {
    const name = page.route.slice(CONFIG.length);
    return { name: FOLDERS.has(name) ? `${name}/index` : name, title: page.title };
  });

// Um cabeçalho só em todas as telas: voltar com a seta, título pequeno no meio e a ação de cada tela à direita.
export default function ConfigLayout() {
  const router = useRouter();
  const glass = useGlassHeader();
  const { theme } = useUnistyles();
  const headerTitleStyle = { color: theme.tokens.text.primary, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold };
  return (
    <Stack screenOptions={({ route, navigation }) => ({
      ...glass,
      headerTitleAlign: 'center',
      headerTitleStyle,
      // A raiz da pilha não ganha "voltar" sozinha, e páginas como o Status abrem direto de fora, já como raiz.
      ...(navigation.getState().routes[0]?.key === route.key ? { headerLeft: () => <HeaderBack onPress={() => router.back()} /> } : {}),
    })}>
      <Stack.Screen name="index" options={{ title: m.config_modal_titulo() }} />
      <Stack.Screen name="group/[id]" />
      {PAGES.map((page) => <Stack.Screen key={page.name} name={page.name} options={{ title: page.title() }} />)}
      <Stack.Screen name="manual/[id]" options={{ title: m.manual_title() }} />
      <Stack.Screen name="atualizacoes/[id]" options={{ title: m.updates_history_title() }} />
    </Stack>
  );
}
