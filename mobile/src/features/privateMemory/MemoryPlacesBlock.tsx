import { useState } from 'react';
import { Text, TextInput, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { intlLocale, memoryPlaceName, projectPlace, tildePath, type MemoryPlaceId, type MemoryPlaces, type MemoryProject } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { TourAnchor } from '../tour/TourAnchor';
import { usePalette } from '../assistant/AssistantPageParts';
import { Badge, Foot, Group, LinkRow, Row, Section, SectionCount, StateRow, Value } from './pageParts';
import { filterProjects } from './memoryPageModel';
import type { Load } from './useMemoryPage';

/** Quantos projetos aparecem antes do "Mostrar todos", como no mock. */
const FIRST = 5;

/** Para onde a linha leva: um lugar de notas ou as decisões da equipe. */
export type PlaceTarget = { place: MemoryPlaceId | 'equipe'; name: string; dir?: string; team?: boolean };

/** "O que ela guardou": Pessoal, Conhecimento, decisões da equipe e os projetos, com filtro. */
export function MemoryPlacesBlock({ places, onRetry, onOpen }: {
  places: Load<MemoryPlaces>; onRetry: () => void; onOpen: (target: PlaceTarget) => void;
}) {
  const title = m.mobile_memory_saved();
  if (places.kind === 'off') return <Section title={title}><StateRow text={m.mobile_memory_off_hint()} /></Section>;
  if (places.kind === 'loading') return <Section title={title}><StateRow text={m.comum_carregando()} /></Section>;
  if (places.kind === 'error') {
    return <Section title={title}><StateRow error text={places.text} retryLabel={m.lista_tentar_novamente()} onRetry={onRetry} /></Section>;
  }
  const { layers, team, projects, team_supported } = places.data;
  const count = (id: 'pessoal' | 'conhecimento') => layers.find((l) => l.id === id)?.count ?? 0;
  const locale = intlLocale();
  const layer = (id: 'pessoal' | 'conhecimento', icon: 'User' | 'Lightbulb', hint: string) => {
    const name = memoryPlaceName(id);
    return <Row key={id} icon={icon} accent title={name} description={hint} chevron right={<Value text={count(id).toLocaleString(locale)} />}
      onPress={() => onOpen({ place: id, name })} />;
  };
  return (
    <Section title={title}>
      <Group>
        {layer('pessoal', 'User', m.mobile_memory_personal_hint())}
        {layer('conhecimento', 'Lightbulb', m.mobile_memory_knowledge_hint())}
        {team_supported ? <TourAnchor id="settings-memory-team"><Row icon="Users" accent title={m.mobile_memory_team()} chevron
          description={team.orgs.length ? team.orgs.map((o) => m.mobile_memory_team_org({ org: o.org_name, team: o.name })).join(', ') : undefined}
          right={team.drafts > 0 ? <Badge n={team.drafts} /> : null}
          label={team.drafts > 0 ? m.mobile_memory_team_drafts({ n: team.drafts }) : m.mobile_memory_team()}
          onPress={() => onOpen({ place: 'equipe', name: m.mobile_memory_team() })} /></TourAnchor> : null}
      </Group>
      <Projects projects={projects} team={team_supported} onOpen={onOpen} />
    </Section>
  );
}

function Projects({ projects, team, onOpen }: { projects: MemoryProject[]; team: boolean; onOpen: (target: PlaceTarget) => void }) {
  const p = usePalette();
  const [query, setQuery] = useState('');
  const [all, setAll] = useState(false);
  const locale = intlLocale();
  const found = filterProjects(projects, query);
  // Com texto no filtro, todos os que casam aparecem: a pessoa já disse o que procura.
  const shown = all || query.trim() ? found : found.slice(0, FIRST);
  const more = found.length - shown.length;
  return (
    <View style={styles.projects}>
      <View style={styles.sh}>
        <Text style={[styles.shText, { color: p.sub }]} accessibilityRole="header">{m.mobile_memory_projects()}</Text>
        <SectionCount text={projects.length.toLocaleString(locale)} />
      </View>
      {projects.length ? <View style={[styles.search, { backgroundColor: p.s2 }]}>
        <Icon name="Search" size={16} color={p.ter} />
        <TextInput value={query} onChangeText={setQuery} placeholder={m.mobile_memory_projects_filter()} placeholderTextColor={p.ter}
          autoCapitalize="none" autoCorrect={false} clearButtonMode="while-editing" returnKeyType="search"
          accessibilityLabel={m.mobile_memory_projects_filter()} style={[styles.input, { color: p.ink }]} />
      </View> : null}
      {!projects.length ? <StateRow text={m.mobile_memory_projects_none()} />
        : !found.length ? <StateRow text={m.mobile_memory_projects_no_match()} />
        : <Group>
          {shown.map((project) => {
            const where = tildePath(project.path ?? project.dir);
            return <Row key={project.id} icon="Folder" title={project.label} chevron
              description={project.paused ? m.mobile_memory_project_paused({ where }) : where}
              right={<Value text={project.count ? project.count.toLocaleString(locale) : m.mobile_memory_project_empty()} />}
              onPress={() => onOpen({ place: projectPlace(project.id), name: project.label, dir: project.dir, team })} />;
          })}
          {more > 0 ? <LinkRow label={m.mobile_memory_projects_all({ n: more })} onPress={() => setAll(true)} /> : null}
        </Group>}
      <Foot>{m.mobile_memory_projects_foot()}</Foot>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  projects: { marginTop: theme.base.space[4] },
  sh: { flexDirection: 'row', justifyContent: 'space-between', marginHorizontal: theme.base.space[1], marginBottom: theme.base.space[1.5] },
  shText: { fontSize: theme.base.text.xs },
  search: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3], marginBottom: theme.base.space[2], minHeight: 40 },
  input: { flex: 1, fontSize: theme.base.text.sm, paddingVertical: theme.base.space[2] },
}));
