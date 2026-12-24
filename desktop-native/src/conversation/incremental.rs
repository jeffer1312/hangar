use std::collections::{HashMap, HashSet, VecDeque};
use serde_json::Value;
use super::{Activity, ActivityTask, AgentBatches, AgentRun, Item, ShellRun, Task, TaskStatus, Tool, View,
    active_tasks_slot, command_label, fold_tasks, has_open_tasks, is_agent_call, is_linked_call, is_task_call, joins_thinking, loose_id,
    task_status, tool_key, whole_list, word_after, shown_agent_id, agent_run, codex_agent_identity,
    is_codex_agent_spawn, is_codex_agent_followup, opens_card, GROUP_MIN};
use crate::api::dto::{ChatEvent, ChatEventExt as _};

/// A região anterior a `from` conserva linhas e conteúdo, não apenas os eventos.
#[derive(Clone, Copy, Debug)]
pub struct Delta {
    pub from: usize,
    pub previous_len: usize,
    pub stable_events: usize,
    pub full: bool,
    pub activity_changed: bool,
}

#[derive(Default)]
pub struct Incremental {
    pub items: Vec<Item>,
    pub paired: HashMap<usize, usize>,
    pub orphans: HashSet<usize>,
    pub activity: Activity,
    pub pinned: HashSet<usize>,
    /// Chamadas que pediram um subagente do Hangar, guardadas para o painel não varrer a conversa a cada desenho.
    linked: Vec<usize>,
    batches: AgentBatches,
    /// Lotes (pela primeira chamada) com alguém rodando.
    held: HashSet<usize>,
    running_count: usize,
    activity_badge: usize,
    cursor: usize,
    view: Option<View>,
    open: HashMap<String, VecDeque<usize>>,
    activity_fold: ActivityFold,
    agent_states: HashMap<String, (bool, Option<f64>)>,
    agent_states_required: bool,
    agents_dirty: bool,
    known_children: HashSet<String>,
    children_dirty: bool,
    turn: super::mid_turn::MidTurn,
    turn_running: bool,
    /// Um evento comum fecha a sequência estrutural anterior, mesmo que sua linha seja deduplicada.
    frontier: usize,
    segments: Vec<usize>,
    /// Mensagem que não aparece, por evento: lida de novo a cada trecho refeito.
    hidden: Vec<bool>,
    /// A última mensagem, à vista ou escondida.
    last_spoken: Option<usize>,
    starts: Vec<usize>,
    ids: Vec<String>,
    seen: HashSet<String>,
    first_task: Option<String>,
    task_frontier: Option<usize>,
    task_item: Option<(usize, usize)>,
    tasks: Vec<Task>,
}

/// O que aparece entre duas chamadas as separa em grupos diferentes.
fn closes_run(event: &ChatEvent) -> bool {
    event.is_progress_update() || !matches!(event.kind.as_str(), "tool_use" | "tool_result" | "thinking")
}

impl Incremental {
    // O retrato ordena os agentes ativos primeiro; a cauda não visita os já concluídos.
    pub fn running_agents(&self) -> impl Iterator<Item = &AgentRun> { self.activity.agents[..self.running_count].iter() }
    pub fn activity_badge(&self) -> usize { self.activity_badge }

    pub fn require_agent_states(&mut self, required: bool) {
        if self.agent_states_required != required {
            self.agent_states_required = required;
            self.agents_dirty = true;
        }
    }

    pub fn set_agent_states(&mut self, states: impl IntoIterator<Item = (String, bool, Option<f64>)>) {
        let states = states.into_iter().map(|(id, running, ended)| (id, (running, ended))).collect();
        if self.agent_states != states {
            self.agent_states = states;
            self.agents_dirty = true;
        }
    }

    pub fn known_children(&self) -> &HashSet<String> { &self.known_children }

    pub fn set_known_children(&mut self, children: HashSet<String>) {
        if self.known_children != children {
            self.known_children = children;
            self.children_dirty = true;
        }
    }

    /// A última fala de um turno automático espera no painel enquanto ele corre; devolve se a troca muda alguma linha.
    pub fn set_turn_running(&mut self, running: bool) -> bool {
        let changed = self.turn_running != running && !self.turn.open().is_empty();
        self.turn_running = running;
        changed
    }

    /// O turno em curso foi aberto por filha, vigia ou plugin. Só com o filtro ligado.
    pub fn automatic_turn(&self) -> bool { self.turn.automatic() }

    /// Fala do meio de um turno automático: está no painel de coordenação, e não na conversa.
    pub fn is_mid_turn(&self, event: usize) -> bool { self.turn.holds(event, self.turn_running) }

    pub fn cursor(&self) -> usize { self.cursor }

    /// Nenhuma mensagem veio depois da chamada, nem uma escondida, que também abre ou fecha o turno.
    pub fn nothing_said_after(&self, call: usize) -> bool { self.last_spoken.is_none_or(|last| call > last) }

    /// Os subagentes do Hangar abertos nesta conversa, na ordem; a chamada repetida no histórico conta uma vez.
    pub fn linked_calls(&self, events: &[ChatEvent]) -> Vec<super::LinkedCall> {
        let mut ids = HashSet::new();
        self.linked.iter().filter(|&&call| ids.insert(&events[call].id)).filter_map(|&call| super::linked_call(events, Tool { call, result: self.paired.get(&call).copied() })).collect()
    }

    /// Os subagentes abertos com o nome `name`, do mais novo ao mais antigo, com o lugar da chamada em `events`.
    pub fn linked_calls_named(&self, events: &[ChatEvent], name: &str) -> impl Iterator<Item = (usize, super::LinkedCall)> {
        self.linked.iter().rev().filter_map(move |&call| Some((call, super::linked_call(events, Tool { call, result: self.paired.get(&call).copied() })?)))
            .filter(move |(_, call)| call.name == name)
    }

    /// Os lotes inteiros das chamadas `calls`, na ordem em que foram lançados: cada chamada com a primeira do lote dela.
    pub fn agents_beside(&self, calls: impl Iterator<Item = usize>) -> Vec<(usize, usize)> {
        let lots: HashSet<usize> = calls.filter_map(|call| self.batches.first.get(&call).copied()).collect();
        let mut out: Vec<(usize, usize)> = self.batches.first.iter().filter(|(_, first)| lots.contains(first)).map(|(call, first)| (*call, *first)).collect();
        out.sort_unstable();
        out
    }

    pub fn is_hidden(&self, event: usize) -> bool { self.hidden.get(event) == Some(&true) }

    pub fn update(&mut self, events: &[ChatEvent], stable: usize, view: View) -> Delta {
        let previous_len = self.items.len();
        let full = self.view != Some(view) || self.children_dirty || stable < self.cursor || events.len() < self.cursor;
        let mut turned = Vec::new();
        if !full && view.filter_child_chatter {
            let mut said = self.turn.open().to_vec();
            for (i, event) in events.iter().enumerate().skip(self.cursor) { self.turn.push(i, event, &self.known_children); }
            said.extend(self.turn.open());
            // A fala que continua aberta vem nas duas listas.
            said.sort_unstable();
            said.dedup();
            said.retain(|&i| self.hidden.get(i).is_some_and(|hidden| *hidden != self.is_mid_turn(i)));
            turned = said;
        }
        if full {
            let states = std::mem::take(&mut self.agent_states);
            let required = self.agent_states_required;
            let running = self.turn_running;
            let known_children = std::mem::take(&mut self.known_children);
            *self = Self::default();
            self.agent_states = states;
            self.agent_states_required = required;
            self.known_children = known_children;
            self.turn_running = running;
            if view.filter_child_chatter { self.turn = super::mid_turn::MidTurn::of(events, &self.known_children); }
        }
        if !full && turned.is_empty() && self.cursor == events.len() && !self.agents_dirty {
            return Delta { from: previous_len, previous_len, stable_events: stable, full: false, activity_changed: false };
        }
        let stable = turned.first().map_or(stable, |&first| stable.min(first));
        let mut boundary = self.turn_over(events, view, &turned).min(self.frontier);
        let previous_task_frontier = self.task_frontier;
        let mut tasks_changed = full;
        let mut activity_changed = full || self.agents_dirty;
        self.agents_dirty = false;
        for (i, event) in events.iter().enumerate().skip(self.cursor) {
            self.segments.push(self.frontier);
            let hidden = super::hidden_message(event, view, &self.known_children) || self.is_mid_turn(i);
            self.hidden.push(hidden);
            if event.kind == "assistant_msg" || event.kind == "user_msg" && !event.queued() { self.last_spoken = Some(i); }
            // Mensagem escondida não fecha a sequência: o grupo passa por cima dela.
            if closes_run(event) && !hidden {
                self.frontier = i + 1;
            }
            if event.kind == "tool_use" {
                if is_linked_call(event) { self.linked.push(i); }
                if let Some(key) = tool_key(event) { self.open.entry(key.to_owned()).or_default().push_back(i); }
                if is_task_call(event.tool_name.as_deref()) {
                    self.first_task.get_or_insert_with(|| format!("tasks-{}", event.id));
                    self.task_frontier = Some(self.segments[i]);
                    tasks_changed = true;
                }
            } else if event.kind == "tool_result" {
                let call = tool_key(event).and_then(|key| self.open.get_mut(key)).and_then(VecDeque::pop_front);
                if let Some(call) = call {
                    self.paired.insert(call, i);
                    boundary = boundary.min(self.segments[call]);
                    tasks_changed |= is_task_call(events[call].tool_name.as_deref());
                } else { self.orphans.insert(i); }
            }
            self.batches.push(i, event, hidden || super::dropped_thinking(event, view), self.orphans.contains(&i));
            activity_changed |= self.activity_fold.push(i, event);
        }
        if activity_changed {
            self.activity = self.activity_fold.snapshot();
            for agent in &mut self.activity.agents {
                if let Some(&(running, ended)) = self.agent_states.get(&agent.id)
                    .or_else(|| match &agent.agent_id {
                        Some(id) => self.agent_states.get(id),
                        None => agent.agent_path.as_ref().and_then(|path| self.agent_states.get(path)),
                    }) {
                    agent.running = running;
                    agent.finished_at = if running { None } else { ended.or(agent.finished_at) };
                } else if self.agent_states_required {
                    agent.running = false;
                }
            }
            self.activity.agents.sort_by_key(|agent| !agent.running);
            self.running_count = self.activity.agents.iter().take_while(|agent| agent.running).count();
            self.activity_badge = self.activity.badge();
            let pinned: HashSet<_> = self.running_agents().map(|agent| agent.call).collect();
            for call in pinned.symmetric_difference(&self.pinned) {
                boundary = boundary.min(self.segments[*call]);
            }
            self.held = self.batches.held(&pinned);
            self.pinned = pinned;
        }
        if !turned.is_empty() { self.held = self.batches.held(&self.pinned); }
        // O resultado de um create pode validar updates antigos e mover o bloco único de tarefas.
        // Enquanto houver passos abertos, o bloco acompanha o fim absoluto do chat (abaixo das ações e pensamentos).
        let was_open = view.tasks && !self.tasks.is_empty() && has_open_tasks(&self.tasks);
        let previous_task_item_start = self.task_item.map(|(_, start)| start);
        if view.tasks && tasks_changed {
            self.tasks = fold_tasks(events, &self.paired);
            if let Some(start) = previous_task_frontier { boundary = boundary.min(start); }
        }
        let is_open = view.tasks && !self.tasks.is_empty() && has_open_tasks(&self.tasks);
        if view.tasks && (tasks_changed || was_open || is_open) {
            if let Some(start) = previous_task_item_start { boundary = boundary.min(start); }
            if !is_open && let Some(start) = self.task_frontier { boundary = boundary.min(start); }
        }
        let from = self.starts.partition_point(|start| *start < boundary);
        for id in self.ids.drain(from..) { self.seen.remove(&id); }
        self.items.truncate(from);
        self.starts.truncate(from);
        if self.task_item.is_some_and(|(pos, _)| pos >= from) {
            self.task_item = None;
        }
        for (start, item) in self.build_suffix(events, boundary, view) {
            let id = item.id(events);
            if !self.seen.insert(id.clone()) { continue; }
            if matches!(item, Item::Tasks { .. }) {
                self.task_item = Some((self.items.len(), start));
            }
            self.starts.push(start);
            self.ids.push(id);
            self.items.push(item);
        }
        self.cursor = events.len();
        self.view = Some(view);
        Delta { from, previous_len, stable_events: if full { 0 } else { stable }, full, activity_changed }
    }

    /// Falas já lidas, em ordem, que saem da conversa ou voltam a ela: refaz os trechos dali em diante e devolve de onde as linhas mudam.
    fn turn_over(&mut self, events: &[ChatEvent], view: View, said: &[usize]) -> usize {
        let Some(&first) = said.first() else { return usize::MAX };
        for &i in said { self.hidden[i] = !self.hidden[i]; }
        let boundary = self.segments[first];
        self.frontier = boundary;
        self.batches = AgentBatches::default();
        for (i, event) in events[..self.cursor].iter().enumerate() {
            let hidden = self.hidden[i];
            if i >= first {
                self.segments[i] = self.frontier;
                if closes_run(event) && !hidden { self.frontier = i + 1; }
                if event.kind == "tool_use" && is_task_call(event.tool_name.as_deref()) { self.task_frontier = Some(self.segments[i]); }
            }
            self.batches.push(i, event, hidden || super::dropped_thinking(event, view), self.orphans.contains(&i));
        }
        boundary
    }

    fn build_suffix(&self, events: &[ChatEvent], start: usize, view: View) -> Vec<(usize, Item)> {
        let mut items = Vec::new();
        let mut run = Vec::new();
        let mut thinking = Vec::new();
        let mut tasks_at = None;
        let merge = view.merge_thinking || view.thinking_capsule;
        let flush_run = |run: &mut Vec<Tool>, items: &mut Vec<(usize, Item)>| {
            let has_thinking = view.thinking_capsule && super::has_visible_thinking(events, run);
            if run.len() >= GROUP_MIN || (view.merge_thinking || view.every_run_groups || has_thinking) && !run.is_empty() {
                let first = run[0].call;
                items.push((first, Item::Group { id: format!("g-{}", events[first].id), tools: std::mem::take(run) }));
            } else { items.extend(run.drain(..).map(|tool| (tool.call, Item::Tool(tool)))); }
        };
        let flush_thinking = |thinking: &mut Vec<usize>, items: &mut Vec<(usize, Item)>| {
            if let Some(&first) = thinking.first() {
                items.push((first, Item::Thinking { id: format!("p-{}", events[first].id), parts: std::mem::take(thinking) }));
            }
        };
        for (i, event) in events.iter().enumerate().skip(start) {
            if self.pinned.contains(&i) || self.batches.is_held(i, &self.held) { continue; }
            match event.kind.as_str() {
                "tool_result" if !self.orphans.contains(&i) => continue,
                "tool_result" if tool_key(event).is_some_and(|key| key.starts_with("task:")) => continue,
                "thinking" if event.is_progress_update() => {}
                "thinking" if merge => {
                    if super::is_visible_thinking(event) || (view.merge_thinking && !view.thinking_capsule) {
                        run.push(Tool { call: i, result: None });
                    }
                    continue;
                }
                "thinking" => { flush_run(&mut run, &mut items); thinking.push(i); continue; }
                "tool_use" if view.tasks && is_task_call(event.tool_name.as_deref()) => {
                    flush_thinking(&mut thinking, &mut items);
                    flush_run(&mut run, &mut items);
                    tasks_at = Some((items.len(), i));
                    continue;
                }
                "tool_use" if !thinking.is_empty() && joins_thinking(view.thinking, event.tool_name.as_deref()) && !is_linked_call(event) => { thinking.push(i); continue; }
                _ => {}
            }
            if self.hidden[i] { continue; }
            flush_thinking(&mut thinking, &mut items);
            if event.kind == "tool_use" {
                let tool = Tool { call: i, result: self.paired.get(&i).copied() };
                if opens_card(events, tool) {
                    flush_run(&mut run, &mut items);
                    if !self.batches.join(items.last_mut().map(|(_, item)| item), tool, events) { items.push((i, Item::Tool(tool))); }
                } else { run.push(tool); }
                continue;
            }
            flush_run(&mut run, &mut items);
            items.push((i, if event.kind == "tool_result" { Item::Orphan(i) } else { Item::Event(i) }));
        }
        flush_run(&mut run, &mut items);
        flush_thinking(&mut thinking, &mut items);
        if view.tasks && !self.tasks.is_empty() && let Some(id) = self.first_task.clone() {
            if has_open_tasks(&self.tasks) {
                let slot = active_tasks_slot(items.len());
                let item_start = items.get(slot).map(|(s, _)| *s)
                    .unwrap_or_else(|| items.last().map_or(start, |(s, _)| *s));
                items.insert(slot, (item_start, Item::Tasks { id, tasks: self.tasks.clone() }));
            } else if let Some((at, task_start)) = tasks_at {
                items.insert(at, (task_start, Item::Tasks { id, tasks: self.tasks.clone() }));
            }
        }
        items
    }
}

/// Estado de redução da atividade; as listas visuais não guardam vínculos pendentes.
#[derive(Default)]
struct ActivityFold {
    resulted: HashMap<String, Option<f64>>,
    background: HashMap<String, String>,
    finished_early: HashMap<String, Option<f64>>,
    // Colega de equipe -> hora do último SendMessage para ele; aviso de ocioso anterior chegou atrasado.
    woken: HashMap<String, f64>,
    // agentId parado esperando o próprio trabalho de fundo; sai no fim ou na retomada.
    waiting: HashSet<String>,
    shell_pending: HashSet<String>,
    shell_calls: HashSet<String>,
    agent_calls: HashSet<String>,
    // Agent/AgentSwarm sem tool_result ainda: em primeiro plano bloqueia o pai; se o pai seguiu ou foi interrompido, acabou.
    foreground_pending: HashSet<String>,
    codex_calls: HashSet<String>,
    codex_resume: HashMap<String, String>,
    agent_ids: HashMap<String, String>,
    agent_descs: HashMap<String, String>,
    agents: Vec<AgentRun>,
    shells: Vec<ShellRun>,
    created: Vec<(ActivityTask, bool)>,
    whole: Option<Vec<(ActivityTask, bool)>>,
    // Hora do último script REPL: agente lançado de dentro dele começa ali, como em `fold_activity`.
    script_start: Option<f64>,
}

impl ActivityFold {
    fn finish(&mut self, id: &str, at: Option<f64>) -> bool {
        let waited = self.waiting.remove(id);
        if let Some(call) = self.background.get(id) {
            super::record_completion(&mut self.resulted, call.clone(), at) || waited
        } else { super::record_completion(&mut self.finished_early, id.to_owned(), at); false }
    }

    fn push(&mut self, i: usize, event: &ChatEvent) -> bool {
        let mut closed_foreground = false;
        let clears_foreground = matches!(event.kind.as_str(), "assistant_msg" | "thinking")
            || (event.kind == "notice" && matches!(event.text.as_deref(), Some("interrupted" | "turn_aborted")))
            || (event.kind == "user_msg" && !event.id.starts_with("queued-")
                && !event.text.as_deref().is_some_and(|t| t.contains("<task-notification>")));
        if clears_foreground && !self.foreground_pending.is_empty() {
            for call in self.foreground_pending.drain() {
                closed_foreground |= super::record_completion(&mut self.resulted, call, event.ts);
            }
        }
        let step_changed = match event.kind.as_str() {
            "tool_result" => {
                let Some(id) = tool_key(event) else { return closed_foreground };
                self.foreground_pending.remove(id);
                if let Some(target) = self.codex_resume.remove(id) {
                    if event.is_error == Some(true) { return false; }
                    return self.background.get(&target).is_some_and(|call| self.resulted.remove(call).is_some());
                }
                // Parada pelo usuário: o aviso do Claude Code traz só a descrição, sem task-id. Cada citação fecha o
                // lançamento aberto mais antigo com ela; dois com a mesma descrição não saem juntos.
                if let Some(stopped) = id.strip_prefix("task:stopped:") {
                    let open = self.agents.iter().map(|a| a.id.clone()).find(|call| self.agent_descs.get(call).is_some_and(|d| d == stopped)
                        && self.background.values().any(|c| c == call) && !self.resulted.contains_key(call));
                    return open.is_some_and(|call| super::record_completion(&mut self.resulted, call, event.ts));
                }
                if let Some(task) = id.strip_prefix("task:waiting:") {
                    if matches!((self.woken.get(task), event.ts), (Some(&since), Some(at)) if at < since) { return false; }
                    return self.waiting.insert(task.to_owned());
                }
                if let Some(task) = id.strip_prefix("task:") {
                    if matches!((self.woken.get(task), event.ts), (Some(&since), Some(at)) if at < since) { return false; }
                    return self.finish(task, event.ts);
                }
                let text = event.result.as_deref().unwrap_or("");
                if self.codex_calls.contains(id) && event.is_error != Some(true) {
                    let (agent_id, agent_path) = codex_agent_identity(text);
                    let key = agent_id.as_ref().or(agent_path.as_ref()).cloned();
                    if let Some(agent) = self.agents.iter_mut().find(|agent| agent.id == id) {
                        agent.agent_id = agent_id;
                        agent.agent_path = agent_path;
                    }
                    if let Some(key) = key {
                        if let Some(at) = self.finished_early.remove(&key) { super::record_completion(&mut self.resulted, id.to_owned(), at); }
                        self.background.insert(key, id.to_owned());
                    } else {
                        super::record_completion(&mut self.resulted, id.to_owned(), event.ts);
                    }
                    return true;
                }
                let mut changed = false;
                if self.agent_calls.contains(id) {
                    // O campo estruturado vence o texto, que muda entre versões do Claude Code.
                    let text_launch = text.to_lowercase().contains("async agent launched");
                    let launched = event.bg_agent_id.as_deref().or_else(|| if text_launch { word_after(text, "agentId:") } else { None });
                    if let Some(agent) = shown_agent_id(launched, text) {
                        changed = self.agent_ids.get(id).map(String::as_str) != Some(agent);
                        if changed { self.agent_ids.insert(id.to_owned(), agent.to_owned()); }
                    }
                    if text_launch || launched.is_some() {
                        if let Some(agent) = launched {
                            if let Some(at) = self.finished_early.remove(agent) {
                                changed |= super::record_completion(&mut self.resulted, id.to_owned(), at);
                            }
                            self.background.insert(agent.to_owned(), id.to_owned());
                        }
                        return changed;
                    }
                }
                if self.shell_pending.remove(id) {
                    if let Some(shell) = word_after(text, "Command running in background with ID:") {
                        if let Some(at) = self.finished_early.remove(shell) {
                            changed |= super::record_completion(&mut self.resulted, id.to_owned(), at);
                        }
                        if let Some(run) = self.shells.iter_mut().find(|s| s.id == id) {
                            run.task_id = Some(shell.to_owned());
                            changed = true;
                        }
                        self.background.insert(shell.to_owned(), id.to_owned());
                        return changed;
                    }
                }
                // Mesmo um órfão pode concluir uma chamada futura com o mesmo ID.
                let inserted = super::record_completion(&mut self.resulted, id.to_owned(), event.ts);
                changed || inserted && (self.agent_calls.contains(id) || self.shell_calls.contains(id))
            }
            "user_msg" => {
                let text = event.text.as_deref().unwrap_or("");
                if let Some(notice) = crate::cards::codex_subagent(text) {
                    matches!(notice.status.as_str(), "completed" | "errored" | "failed" | "shutdown" | "not_found")
                        && self.finish(&notice.agent_path, event.ts)
                } else if !text.contains("<task-notification>") || super::interim_notification(text) {
                    false
                } else if let Some(task) = text.split_once("<task-id>").and_then(|(_, rest)| rest.split_once("</task-id>")).map(|(id, _)| id.trim()) {
                    self.finish(task, event.ts)
                } else {
                    false
                }
            }
            "tool_use" => {
                let input = event.tool_input.as_ref();
                let text = |key: &str| input.and_then(|v| v.get(key)).and_then(Value::as_str).map(str::to_owned);
                if is_codex_agent_followup(event.tool_name.as_deref()) {
                    if let Some(target) = text("target").or_else(|| text("agent_id"))
                        && self.background.contains_key(&target) && let Some(send) = tool_key(event) {
                        self.codex_resume.insert(send.to_owned(), target);
                    }
                    return false;
                }
                match event.tool_name.as_deref() {
                    Some("TodoWrite") => { if let Some(list) = whole_list(input, "todos", "content") { self.whole = Some(list); } return true; }
                    Some("update_plan") => { if let Some(list) = whole_list(input, "plan", "step") { self.whole = Some(list); } return true; }
                    // Colega de equipe trabalha em rodadas: a mensagem reabre o que o aviso de ocioso fechou.
                    Some("SendMessage") => {
                        let mut changed = false;
                        for (key, call) in &self.background {
                            if !super::wakes(input, key) { continue; }
                            changed |= self.resulted.remove(call).is_some() | self.waiting.remove(key);
                            if let Some(at) = event.ts { self.woken.insert(key.clone(), at); }
                        }
                        return changed;
                    }
                    Some("TaskCreate") => {
                        let title = text("subject").or_else(|| text("content"))
                            .unwrap_or_else(|| crate::i18n::tr_web("atividade_tarefa_fallback", &HashMap::new()).unwrap_or_else(|| "Tarefa".into()));
                        self.created.push((ActivityTask { title, active_form: text("activeForm"), status: TaskStatus::Pending }, false));
                        return true;
                    }
                    Some(name @ ("TaskUpdate" | "TaskStop")) => {
                        let keys: &[&str] = if name == "TaskStop" { &["task_id", "taskId", "id"] } else { &["taskId", "id"] };
                        let id = loose_id(input, keys);
                        if let Some(task) = self.created.iter_mut().enumerate().find(|(k, _)| (k + 1).to_string() == id).map(|(_, task)| task) {
                            match (name, task_status(input.and_then(|v| v.get("status")))) {
                                ("TaskStop", _) | (_, None) => task.1 = true,
                                (_, Some(status)) => (task.0.status, task.1) = (status, false),
                            }
                        }
                        return true;
                    }
                    _ => {}
                }
                let Some(id) = tool_key(event) else { return false };
                match event.tool_name.as_deref() {
                    Some("REPL") => { self.script_start = event.ts; false }
                    name if is_agent_call(name) => {
                        self.agent_calls.insert(id.to_owned());
                        if is_codex_agent_spawn(name) { self.codex_calls.insert(id.to_owned()); }
                        else { self.foreground_pending.insert(id.to_owned()); }
                        if let Some(raw) = text("description") { self.agent_descs.insert(id.to_owned(), raw); }
                        let mut run = agent_run(event, i, id);
                        if crate::conversation::is_script_call(id) && self.script_start.is_some() { run.started_at = self.script_start; }
                        self.agents.push(run);
                        true
                    }
                    Some("Bash") if input.and_then(|v| v.get("run_in_background")).and_then(Value::as_bool) == Some(true) => {
                        self.shell_pending.insert(id.to_owned());
                        self.shell_calls.insert(id.to_owned());
                        let command = text("command").unwrap_or_default();
                        self.shells.push(ShellRun { id: id.to_owned(), label: command_label(&command), command,
                            description: text("description"), ts: event.ts, running: false, task_id: None });
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        closed_foreground || step_changed
    }

    fn snapshot(&self) -> Activity {
        let mut agents = self.agents.clone();
        let mut shells = self.shells.clone();
        let waiting: HashSet<&str> = self.waiting.iter().filter_map(|id| self.background.get(id).map(String::as_str)).collect();
        for agent in &mut agents {
            agent.running = !self.resulted.contains_key(&agent.id);
            agent.waiting = agent.running && waiting.contains(agent.id.as_str());
            agent.finished_at = self.resulted.get(&agent.id).copied().flatten();
            if let Some(id) = self.agent_ids.get(&agent.id) { agent.agent_id = Some(id.clone()); }
        }
        for shell in &mut shells { shell.running = !self.resulted.contains_key(&shell.id); }
        agents.sort_by_key(|agent| !agent.running);
        shells.sort_by_key(|shell| !shell.running);
        let tasks = self.whole.as_ref().unwrap_or(&self.created).iter().filter(|(_, deleted)| !deleted).map(|(task, _)| task.clone()).collect();
        Activity { agents, shells, tasks }
    }
}

#[cfg(test)]
mod tests;
