import { Stack } from 'expo-router';
import { HelpChat } from '../src/features/demo/HelpScreen';
import { MachinePage } from '../src/features/machines/MachinePage';
import { useGlassHeader } from '../src/ui/glassHeader';
import * as m from '@hangar/core/src/paraglide/messages';

export default function HelpRoute() {
  const header = useGlassHeader();
  return <>
    <Stack.Screen options={header} />
    <MachinePage title={m.help_title()}><HelpChat /></MachinePage>
  </>;
}
