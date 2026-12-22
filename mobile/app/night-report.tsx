import { useLocalSearchParams } from 'expo-router';
import { NightReport } from '../src/features/night/NightReport';

export default function NightReportRoute() {
  const params = useLocalSearchParams<{ id?: string | string[] }>();
  return <NightReport id={(Array.isArray(params.id) ? params.id[0] : params.id) ?? null} />;
}
