import { useLocalSearchParams } from 'expo-router';
import { NightList, type NightListKind } from '../src/features/night/NightReport';

const KINDS: readonly string[] = ['waiting', 'choices', 'finished'] satisfies NightListKind[];

export default function NightListRoute() {
  const params = useLocalSearchParams<{ id?: string | string[]; kind?: string | string[] }>();
  const id = (Array.isArray(params.id) ? params.id[0] : params.id) ?? '';
  const kind = (Array.isArray(params.kind) ? params.kind[0] : params.kind) ?? '';
  return <NightList id={id} kind={KINDS.includes(kind) ? kind as NightListKind : 'waiting'} />;
}
