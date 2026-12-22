import { Pressable, Text } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { StyleSheet } from 'react-native-unistyles';
import { tildePath } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../../ui/Toast';
import { usePalette } from '../assistant/AssistantPageParts';
import { Group, Row, Section } from './pageParts';

/** "Onde ficam os arquivos": a pasta das notas e o Copiar. */
export function MemoryFilesBlock({ dir }: { dir: string }) {
  const p = usePalette();
  const copy = () => {
    Clipboard.setStringAsync(dir).then(() => toast.ok(m.mobile_memory_copied()), () => toast.erro(m.erro_desconhecido()));
  };
  return (
    <Section title={m.mobile_memory_files()}>
      <Group>
        <Row icon="Folder" title={tildePath(dir)} description={m.mobile_memory_files_hint()}
          right={<Pressable onPress={copy} hitSlop={12} accessibilityRole="button" accessibilityLabel={m.mobile_memory_copy_path()}>
            <Text style={[styles.link, { color: p.acc2 }]}>{m.mobile_memory_copy()}</Text>
          </Pressable>} />
      </Group>
    </Section>
  );
}

const styles = StyleSheet.create((theme) => ({ link: { fontSize: theme.base.text.xs } }));
