import { useState } from 'react';
import { View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { intlLocale, memoryPlaceName, memoryRefused, memoryUnreadable, projectPlace, sharedDreamNames, type MemoryPlaceId, type MemoryPlaces, type MemoryProject } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { TourAnchor } from '../tour/TourAnchor';
import { Badge, Foot, Group, LinkRow, Row, SearchBox, Section, StateRow, Value } from './pageParts';
import { filterProjects, projectHint } from './memoryPageModel';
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
  const locale = intlLocale();
  const layer = (id: 'pessoal' | 'conhecimento', icon: 'User' | 'Lightbulb', hint: string) => {
    const name = memoryPlaceName(id);
    const saved = layers.find((l) => l.id === id);
    const problem = [memoryUnreadable(saved?.unreadable), memoryRefused(saved?.refused)].filter(Boolean).join(' · ');
    return <Row key={id} icon={icon} accent title={name} description={problem || hint} chevron
      label={problem ? `${name}. ${problem}` : undefined}
      right={<Value text={(saved?.count ?? 0).toLocaleString(locale)} />}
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
  const [query, setQuery] = useState('');
  const [all, setAll] = useState(false);
  const locale = intlLocale();
  const found = filterProjects(projects, query);
  const twice = sharedDreamNames(projects.map(({ label }) => ({ name: label })));
  // Com texto no filtro, todos os que casam aparecem: a pessoa já disse o que procura.
  const shown = all || query.trim() ? found : found.slice(0, FIRST);
  const more = found.length - shown.length;
  return (
    <View style={styles.projects}>
      {projects.length ? <SearchBox value={query} onChange={setQuery} placeholder={m.mobile_memory_projects_filter()} /> : null}
      {!projects.length ? <StateRow text={m.mobile_memory_projects_none()} />
        : !found.length ? <StateRow text={m.mobile_memory_projects_no_match()} />
        : <Group>
          {shown.map((project) => (
            <Row key={project.id} icon="Folder" accent title={project.label} chevron
              description={projectHint(project, twice.has(project.label))}
              label={[project.label, projectHint(project, twice.has(project.label))].filter(Boolean).join('. ')}
              right={<Value text={project.count ? project.count.toLocaleString(locale) : m.mobile_memory_project_empty()} />}
              onPress={() => onOpen({ place: projectPlace(project.id), name: project.label, dir: project.dir, team })} />
          ))}
          {more > 0 ? <LinkRow label={m.mobile_memory_projects_all({ n: more })} onPress={() => setAll(true)} /> : null}
        </Group>}
      {projects.length ? <Foot>{m.mobile_memory_projects_foot()}</Foot> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  projects: { gap: theme.base.space[2], marginTop: theme.base.space[4] },
}));
