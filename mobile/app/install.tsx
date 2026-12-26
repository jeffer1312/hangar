import { Stack } from 'expo-router';
import { InstallSteps } from '../src/features/demo/InstallScreen';
import { MachinePage } from '../src/features/machines/MachinePage';
import { useGlassHeader } from '../src/ui/glassHeader';
import * as m from '@hangar/core/src/paraglide/messages';

export default function InstallRoute() {
  const header = useGlassHeader();
  return <>
    <Stack.Screen options={header} />
    <MachinePage title={m.install_title()}><InstallSteps /></MachinePage>
  </>;
}
