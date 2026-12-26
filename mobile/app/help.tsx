import { Stack } from 'expo-router';
import { HelpScreen } from '../src/features/demo/HelpScreen';
import { useGlassHeader } from '../src/ui/glassHeader';

export default function HelpRoute() {
  const header = useGlassHeader();
  return <>
    <Stack.Screen options={header} />
    <HelpScreen />
  </>;
}
