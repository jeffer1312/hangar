import { useLocalSearchParams } from 'expo-router';
import { PortTunnelScreen } from '../../../../src/chat/PortTunnelScreen';
import { one, portFromParam, tunnelPathFromParam } from '../../../../src/chat/tools/pageRoute';

export default function PortRoute() {
  const params = useLocalSearchParams<{ server: string; name: string; port: string; path?: string }>();
  return <PortTunnelScreen serverId={one(params.server)} name={one(params.name)} port={portFromParam(params.port)}
    path={tunnelPathFromParam(params.path)} />;
}
