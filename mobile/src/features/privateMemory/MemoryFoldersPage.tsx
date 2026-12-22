import { useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet } from 'react-native-unistyles';
import { basename, dreamFolderCountText, dreamFolderText, isDreaming, putDreamConfig, suggestDreamFolders, type DreamConfig, type DreamFolderSuggestion,
  type DreamProject } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Sheet } from '../../ui/Sheet';
import { haptic } from '../../ui/haptics';
import { usePalette } from '../assistant/AssistantPageParts';
import { CwdPicker } from '../create/CwdPicker';
import { useDream, type Dream } from '../dream/useDream';
import { DreamReady } from './DreamFields';
import { useSheet } from './MemorySheets';
import { MemoryScreen } from './MemoryTab';
import { Foot, Group, Row, StateRow } from './pageParts';

/** "Pastas de projetos": as escolhidas, com quantos projetos cada uma tem, tirar e adicionar. */
export function MemoryFoldersPage() {
  const d = useDream();
  return (
    <MemoryScreen title={m.dream_folders_title()}>
      <DreamReady d={d}>{(config, status) => (config.project_folders
        ? <Folders d={d} config={config} chosen={config.project_folders} projects={status.projects} />
        : <StateRow text={m.memory_beta_old()} />)}</DreamReady>
    </MemoryScreen>
  );
}

function Folders({ d, config, chosen, projects }: { d: Dream; config: DreamConfig; chosen: string[]; projects: DreamProject[] }) {
  const p = usePalette();
  const adding = useSheet<DreamFolderSuggestion[]>();
  const searching = useSheet<true>();
  // Uma folha não abre por cima de outra que ainda fecha: a busca espera a de sugestões sair.
  const searchNext = useRef(false);
  const picked = useRef('');
  // O PUT troca a lista inteira: até chegar uma leitura nova, a próxima mudança parte do que o servidor acabou de aceitar.
  const [saved, setSaved] = useState<{ folders: string[]; over: DreamConfig } | null>(null);
  const latest = useRef(config);
  latest.current = config;
  const folders = saved?.over === config ? saved.folders : chosen;
  const { dreamer } = d;
  const running = isDreaming(d);
  const locked = running || d.busy || !dreamer;
  const save = (next: string[]) => {
    if (!dreamer) return;
    void d.act(async () => {
      const reply = await putDreamConfig(dreamer, { project_folders: next });
      setSaved({ folders: reply.project_folders ?? next, over: latest.current });
    }, m.dream_folders_saved());
  };
  const add = (folder: string) => save(folders.includes(folder) ? folders : [...folders, folder]);
  return <>
    {running ? <Foot>{m.mobile_memory_dream_running_note()}</Foot> : null}
    {folders.length ? <Group>
      {folders.map((folder) => {
        const name = basename(folder);
        return <Row key={folder} icon="Folder" accent title={name} description={dreamFolderCountText(folder, projects)}
          right={<Pressable onPress={() => { haptic.selection(); save(folders.filter((f) => f !== folder)); }} disabled={locked} hitSlop={8}
            accessibilityRole="button" accessibilityLabel={m.dream_folders_remove_label({ folder: name })} accessibilityState={{ disabled: locked }}
            style={({ pressed }) => [styles.remove, (pressed || locked) && styles.dim]}>
            <Text style={[styles.text, { color: p.danger }]}>{m.dream_folders_remove()}</Text>
          </Pressable>} />;
      })}
    </Group> : <StateRow text={m.dream_folders_empty()} />}
    <View>
      <Group>
        <Row title={<Text style={[styles.text, { color: p.acc2 }]}>{m.dream_folders_add()}</Text>} label={m.dream_folders_add()} disabled={locked}
          onPress={() => adding.show(suggestDreamFolders(projects, folders))} />
      </Group>
      <Foot>{m.dream_folders_hint()}</Foot>
      <Foot>{m.dream_folders_keep()}</Foot>
    </View>
    {adding.value ? <Sheet open={adding.open} onDismiss={() => {
      adding.gone();
      if (searchNext.current) { searchNext.current = false; searching.show(true); }
    }}>
      <View style={styles.body}>
        <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{m.dream_folders_add()}</Text>
        <Group>
          {adding.value.map(({ folder, count }) => {
            const [name, text] = [basename(folder), dreamFolderText(folder, count)];
            return <Row key={folder} icon="Folder" accent title={name} description={text} label={`${name}. ${text}`} disabled={locked}
              onPress={() => { haptic.selection(); adding.close(); add(folder); }} />;
          })}
          <Row title={m.dream_folders_search()} description={m.dream_folders_search_hint()} chevron disabled={locked}
            onPress={() => { searchNext.current = true; adding.close(); }} />
        </Group>
      </View>
    </Sheet> : null}
    {searching.value && dreamer ? <Sheet open={searching.open} sizes={['large']} scrollable onDismiss={searching.gone}>
      <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.sheet}>
        <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{m.dream_folders_add()}</Text>
        {/* A pasta é da máquina que sonha, que pode não ser a aberta no app. */}
        <Text style={[styles.machine, { color: p.sub }]}>{dreamer.label}</Text>
        <CwdPicker server={dreamer} autoSelect={false} onPick={(path) => { picked.current = path; }}
          onDone={() => { searching.close(); add(picked.current); }} />
      </KeyboardAvoidingView>
    </Sheet> : null}
  </>;
}

const styles = StyleSheet.create((theme) => ({
  text: { fontSize: theme.base.text.sm },
  remove: { minHeight: 44, justifyContent: 'center' },
  dim: { opacity: 0.45 },
  body: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[8], gap: theme.base.space[2] },
  sheet: { flex: 1, minHeight: 480, paddingHorizontal: theme.base.space[4], gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  machine: { fontSize: theme.base.text.xs },
}));
