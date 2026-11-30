import { useRouter } from 'expo-router';
import { RowLayoutEditor } from '../src/features/rowLayout/RowLayoutEditor';

export default function RowLayoutRoute() {
  const router = useRouter();
  return <RowLayoutEditor onClose={() => router.back()} />;
}
