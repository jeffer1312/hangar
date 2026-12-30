//! O que cada linha da barra lateral e cada aba mostram, em que ordem e onde. Escolha deste aparelho, num arquivo
//! próprio: a `Appearance` é `Copy` e não comporta listas.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock, atomic::{AtomicU64, Ordering}};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum View { Sidebar, Conversations, Tabs }

impl View {
    pub const ALL: [View; 3] = [View::Sidebar, View::Conversations, View::Tabs];

    /// A vista em linhas (barra lateral ou Conversas): tem linhas extras, árvore do grupo e as mesmas melhorias.
    pub fn is_list(self) -> bool { self != View::Tabs }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Slot { Line1, Line2, Line3, Line4, Line5, Main, Below, Plate, Hidden }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LabelLook { IconAndName, NameOnly, IconOnly }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AccountLook { DotAndName, DotOnly }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimeLook { Short, Clock }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SummaryLook { OneLine, TwoLines }

/// Uma peça da linha com o jeito dela; o tipo de cada jeito barra combinação que não existe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Item {
    Number, Name, NoTerminal, Badges, Group, Review, Questions, Orphan, Engine, Sync, Diff, ContextPercent, Spacer,
    Model, Plan, Loop, Limit, Dirty, WorkingTime, Children, Ports, Cost, Waiting, Queue,
    Account(AccountLook), Time(TimeLook), Summary(SummaryLook), Machine(LabelLook), Folder(LabelLook), Branch(LabelLook), Repo(LabelLook),
}

/// A peça sem o jeito: o que se compara para piscar e para manter uma de cada.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Number, Name, NoTerminal, Badges, Group, Review, Questions, Orphan, Engine, Sync, Diff, ContextPercent, Spacer,
    Model, Plan, Loop, Limit, Dirty, WorkingTime, Children, Ports, Cost, Waiting, Queue,
    Account, Time, Summary, Machine, Folder, Branch, Repo,
}

impl ItemKind {
    pub const ALL: [ItemKind; 31] = [Self::Number, Self::Name, Self::NoTerminal, Self::Badges, Self::Group, Self::Review,
        Self::Questions, Self::Orphan, Self::Engine, Self::Sync, Self::Diff, Self::ContextPercent, Self::Spacer,
        Self::Model, Self::Plan, Self::Loop, Self::Limit, Self::Dirty, Self::WorkingTime, Self::Children, Self::Ports, Self::Cost, Self::Waiting, Self::Queue,
        Self::Account, Self::Time, Self::Summary, Self::Machine, Self::Folder, Self::Branch, Self::Repo];

    /// A peça no primeiro jeito dela.
    pub fn first(self) -> Item {
        match self {
            Self::Number => Item::Number, Self::Name => Item::Name, Self::NoTerminal => Item::NoTerminal, Self::Badges => Item::Badges,
            Self::Group => Item::Group, Self::Review => Item::Review, Self::Questions => Item::Questions, Self::Orphan => Item::Orphan,
            Self::Engine => Item::Engine, Self::Sync => Item::Sync, Self::Diff => Item::Diff, Self::ContextPercent => Item::ContextPercent,
            Self::Spacer => Item::Spacer, Self::Model => Item::Model, Self::Plan => Item::Plan, Self::Loop => Item::Loop, Self::Limit => Item::Limit,
            Self::Dirty => Item::Dirty, Self::WorkingTime => Item::WorkingTime, Self::Children => Item::Children, Self::Ports => Item::Ports,
            Self::Cost => Item::Cost, Self::Waiting => Item::Waiting, Self::Queue => Item::Queue,
            Self::Account => Item::Account(AccountLook::DotAndName), Self::Time => Item::Time(TimeLook::Short),
            Self::Summary => Item::Summary(SummaryLook::OneLine), Self::Machine => Item::Machine(LabelLook::IconAndName),
            Self::Folder => Item::Folder(LabelLook::IconAndName), Self::Branch => Item::Branch(LabelLook::IconAndName),
            Self::Repo => Item::Repo(LabelLook::IconAndName),
        }
    }

    /// Chave do nome na tela: `native_row_layout_item_<chave>`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Number => "number", Self::Name => "name", Self::NoTerminal => "no_terminal", Self::Badges => "badges", Self::Group => "group",
            Self::Review => "review", Self::Questions => "questions", Self::Orphan => "orphan", Self::Engine => "engine", Self::Sync => "sync",
            Self::Diff => "diff", Self::ContextPercent => "context", Self::Spacer => "spacer", Self::Model => "model", Self::Plan => "plan",
            Self::Loop => "loop", Self::Limit => "limit", Self::Dirty => "dirty", Self::WorkingTime => "working_time", Self::Children => "children", Self::Ports => "ports", Self::Cost => "cost", Self::Waiting => "waiting", Self::Queue => "queue", Self::Account => "account", Self::Time => "time",
            Self::Summary => "summary", Self::Machine => "machine", Self::Folder => "folder", Self::Branch => "branch", Self::Repo => "repo",
        }
    }
}

impl Item {
    pub fn kind(self) -> ItemKind {
        match self {
            Item::Number => ItemKind::Number, Item::Name => ItemKind::Name, Item::NoTerminal => ItemKind::NoTerminal, Item::Badges => ItemKind::Badges,
            Item::Group => ItemKind::Group, Item::Review => ItemKind::Review, Item::Questions => ItemKind::Questions, Item::Orphan => ItemKind::Orphan,
            Item::Engine => ItemKind::Engine, Item::Sync => ItemKind::Sync, Item::Diff => ItemKind::Diff, Item::ContextPercent => ItemKind::ContextPercent,
            Item::Spacer => ItemKind::Spacer, Item::Model => ItemKind::Model, Item::Plan => ItemKind::Plan, Item::Loop => ItemKind::Loop,
            Item::Limit => ItemKind::Limit, Item::Dirty => ItemKind::Dirty, Item::WorkingTime => ItemKind::WorkingTime, Item::Children => ItemKind::Children,
            Item::Ports => ItemKind::Ports, Item::Cost => ItemKind::Cost, Item::Waiting => ItemKind::Waiting, Item::Queue => ItemKind::Queue, Item::Account(_) => ItemKind::Account, Item::Time(_) => ItemKind::Time, Item::Summary(_) => ItemKind::Summary,
            Item::Machine(_) => ItemKind::Machine, Item::Folder(_) => ItemKind::Folder, Item::Branch(_) => ItemKind::Branch, Item::Repo(_) => ItemKind::Repo,
        }
    }

    /// Os jeitos desta peça, na ordem da setinha; peça de um jeito só devolve só ela.
    pub fn looks(self) -> Vec<Item> {
        let label = |make: fn(LabelLook) -> Item| [LabelLook::IconAndName, LabelLook::NameOnly, LabelLook::IconOnly].map(make).to_vec();
        match self {
            Item::Account(_) => vec![Item::Account(AccountLook::DotAndName), Item::Account(AccountLook::DotOnly)],
            Item::Time(_) => vec![Item::Time(TimeLook::Short), Item::Time(TimeLook::Clock)],
            Item::Summary(_) => vec![Item::Summary(SummaryLook::OneLine), Item::Summary(SummaryLook::TwoLines)],
            Item::Machine(_) => label(Item::Machine),
            Item::Folder(_) => label(Item::Folder),
            Item::Branch(_) => label(Item::Branch),
            Item::Repo(_) => label(Item::Repo),
            other => vec![other],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkSize { Large, Small, None }

impl MarkSize {
    /// O lado da marca em cada vista; sem marca, nada.
    pub fn side(self, large: f32, small: f32) -> Option<f32> {
        match self { MarkSize::Large => Some(large), MarkSize::Small => Some(small), MarkSize::None => None }
    }
}
/// `Auto` é o de sempre de cada vista: na barra a marca anima e mostra o selo; na aba, o fim só com a conversa nova.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StateShow { Auto, BadgeOnMark, IconAtEnd, Text }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Height { Fit, Same }
/// Como as sessões de um grupo se ligam ao cabeçalho; nas abas não há cabeçalho e a escolha não vale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupLines { Tree, Strip, None }

/// Melhoria opcional da lista (`ROW_OPTIONS` do core), e cada vista guarda as suas. Todas nascem desligadas.
/// As duas `HideChild*` são só do nativo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowOption { WaitingGroupOnTop, GroupColors, MachineRemoteOnly, GroupRowsTrim, RowAskFill, CollapsedSummary, FilterChips, RowCompact, CollapseAll, CurrentTool,
    HideChildTags, HideChildCount }

impl RowOption {
    pub const ALL: [RowOption; 12] = [Self::WaitingGroupOnTop, Self::GroupColors, Self::MachineRemoteOnly, Self::GroupRowsTrim, Self::RowAskFill,
        Self::CollapsedSummary, Self::FilterChips, Self::RowCompact, Self::CollapseAll, Self::CurrentTool, Self::HideChildTags, Self::HideChildCount];

    /// Nome no arquivo e na telemetria; o texto na tela é `row_option_<chave>` (e `_hint`), lido por `tr_shared`.
    pub fn key(self) -> &'static str {
        match self {
            Self::WaitingGroupOnTop => "waiting_group_on_top", Self::GroupColors => "group_colors", Self::MachineRemoteOnly => "machine_remote_only", Self::GroupRowsTrim => "group_rows_trim",
            Self::RowAskFill => "row_ask_fill", Self::CollapsedSummary => "collapsed_summary", Self::FilterChips => "filter_chips",
            Self::RowCompact => "row_compact", Self::CollapseAll => "collapse_all", Self::CurrentTool => "current_tool",
            Self::HideChildTags => "hide_child_tags", Self::HideChildCount => "hide_child_count",
        }
    }

    /// As que a vista oferece: a aba não tem grupo recolhido, filtro nem compacta, e a máquina nela já é só a de fora. As
    /// etiquetas e o contador das filhas só existem na aba.
    pub fn offered(view: View) -> &'static [RowOption] {
        match view {
            View::Sidebar | View::Conversations => &[Self::WaitingGroupOnTop, Self::GroupColors, Self::MachineRemoteOnly, Self::GroupRowsTrim, Self::RowAskFill, Self::CollapsedSummary,
                Self::FilterChips, Self::RowCompact, Self::CollapseAll, Self::CurrentTool],
            View::Tabs => &[Self::GroupColors, Self::GroupRowsTrim, Self::RowAskFill, Self::CurrentTool, Self::HideChildTags, Self::HideChildCount],
        }
    }

    /// As do "Ligar tudo": as que tiram algo da tela só ligam uma a uma.
    pub fn enabled_together(view: View) -> impl Iterator<Item = RowOption> {
        Self::offered(view).iter().copied().filter(|o| !matches!(o, Self::HideChildTags | Self::HideChildCount))
    }
}

/// Ligada ou não, por opção; no arquivo, um objeto com as chaves de `RowOption::key`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RowOptions {
    /// Quem espera resposta sobe para "Esperando você" com o grupo inteiro; só na ordem automática.
    pub waiting_group_on_top: bool,
    pub group_colors: bool,
    pub machine_remote_only: bool,
    pub group_rows_trim: bool,
    pub row_ask_fill: bool,
    pub collapsed_summary: bool,
    pub filter_chips: bool,
    pub row_compact: bool,
    pub collapse_all: bool,
    pub current_tool: bool,
    /// Sem as etiquetas das filhas na borda de baixo da aba do grupo.
    pub hide_child_tags: bool,
    /// Sem o contador das filhas dentro da aba do grupo.
    pub hide_child_count: bool,
}

impl RowOptions {
    fn for_view(view: View) -> Self { Self { row_ask_fill: view.is_list(), ..Self::default() } }

    fn field(&mut self, option: RowOption) -> &mut bool {
        match option {
            RowOption::WaitingGroupOnTop => &mut self.waiting_group_on_top, RowOption::GroupColors => &mut self.group_colors, RowOption::MachineRemoteOnly => &mut self.machine_remote_only,
            RowOption::GroupRowsTrim => &mut self.group_rows_trim, RowOption::RowAskFill => &mut self.row_ask_fill,
            RowOption::CollapsedSummary => &mut self.collapsed_summary, RowOption::FilterChips => &mut self.filter_chips,
            RowOption::RowCompact => &mut self.row_compact, RowOption::CollapseAll => &mut self.collapse_all,
            RowOption::CurrentTool => &mut self.current_tool,
            RowOption::HideChildTags => &mut self.hide_child_tags, RowOption::HideChildCount => &mut self.hide_child_count,
        }
    }

    pub fn get(mut self, option: RowOption) -> bool { *self.field(option) }

    /// Leitura tolerante: só o que a vista oferece e com valor booleano; o resto fica como de fábrica.
    fn read(value: Option<&Value>, view: View) -> Self {
        let mut options = Self::for_view(view);
        for option in RowOption::offered(view) {
            if let Some(on) = value.and_then(|v| v.get(option.key())).and_then(Value::as_bool) { *options.field(*option) = on; }
        }
        options
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ViewLayout {
    pub slots: Vec<(Slot, Vec<Item>)>,
    pub mark: MarkSize,
    pub state: StateShow,
    /// Anel de contexto em volta da marca; não tem lugar nas faixas.
    pub ring: bool,
    pub height: Height,
    pub group_lines: GroupLines,
    pub options: RowOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    own: Option<OwnRows>,
}

/// Os modelos mudam a posição das peças. Aparência e opções da vista continuam as de agora.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct OwnRows {
    slots: Vec<(Slot, Vec<Item>)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    below: Option<Vec<Item>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RowLayout {
    pub sidebar: ViewLayout,
    pub conversations: ViewLayout,
    pub tabs: ViewLayout,
    /// O que estava sob o nome antes da Compacta: a Completa devolve o mesmo.
    pub tabs_below_saved: Option<Vec<Item>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal { NameAlwaysShows, NameStaysInTab, PlateTakesMachineAndAccount, LineFull(usize), UnknownSlot }

/// O que mudou, para a peça piscar: a geração refaz a animação a cada troca, mesmo da mesma peça.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change { pub piece: Option<ItemKind>, pub generation: u64 }

/// Linhas que a pessoa acrescenta na barra lateral, nesta ordem.
pub const EXTRA_LINES: [Slot; 2] = [Slot::Line4, Slot::Line5];

impl Slot {
    /// Quantas peças cabem além do nome e dos espaços: passou disso a linha corta o que estiver no fim.
    pub fn capacity(self) -> usize {
        match self {
            Slot::Line1 | Slot::Line2 | Slot::Line3 | Slot::Line4 | Slot::Line5 => 8,
            Slot::Main => 5,
            Slot::Below => 4,
            Slot::Plate => 2,
            Slot::Hidden => usize::MAX,
        }
    }
}

fn counted(items: &[Item]) -> usize { items.iter().filter(|i| !matches!(i, Item::Name | Item::Spacer)).count() }

impl View {
    pub fn slots(self) -> &'static [Slot] {
        match self {
            View::Sidebar | View::Conversations => &[Slot::Line1, Slot::Line2, Slot::Line3, Slot::Hidden],
            View::Tabs => &[Slot::Main, Slot::Below, Slot::Plate, Slot::Hidden],
        }
    }
}

/// Um campo do arquivo; valor desconhecido fica com o padrão.
fn pick<T: serde::de::DeserializeOwned>(value: &Value, key: &str) -> Option<T> { value.get(key).cloned().and_then(|v| serde_json::from_value(v).ok()) }

/// As peças que entraram depois do desenho de antes: começam ocultas em toda vista.
fn newer() -> Vec<Item> { use Item::*; vec![Model, Plan, Loop, Limit, Dirty, WorkingTime, Children, Ports, Cost, Waiting, Queue, Repo(LabelLook::IconAndName)] }

/// O guardado da Compacta vem do arquivo: sem nome nem repetição, e só o que cabe sob o nome (mais a marca de sem terminal).
fn valid_saved(saved: Vec<Item>) -> Vec<Item> {
    let mut seen = std::collections::HashSet::new();
    let mut below = 0;
    saved.into_iter().filter(|item| match item {
        Item::Name => false,
        Item::Spacer => true,
        Item::NoTerminal => seen.insert(ItemKind::NoTerminal),
        other => seen.insert(other.kind()) && { below += 1; below <= Slot::Below.capacity() },
    }).collect()
}

/// As peças do editor por assunto, fora o nome e o espaço, que não se ligam nem desligam.
pub const PIECE_GROUPS: [(&str, &[ItemKind]); 5] = {
    use ItemKind::*;
    [("who", &[Account, Machine, Number, Model, Group]),
        ("doing", &[Summary, Time, Badges, Questions, Waiting, WorkingTime, Plan, Queue]),
        ("code", &[Branch, Repo, Folder, Sync, Diff, Review, Dirty]),
        ("usage", &[ContextPercent, Cost, Limit]),
        ("technical", &[NoTerminal, Engine, Orphan, Children, Loop, Ports])]
};

/// Os modelos prontos do editor: só dizem onde cada peça fica; o jeito de cada uma e as outras escolhas não mudam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset { Lean, Balanced, Full }

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Lean, Preset::Balanced, Preset::Full];

    fn lanes(self, view: View) -> Vec<(Slot, Vec<ItemKind>)> {
        use ItemKind::*;
        use Slot::{Below, Line1, Line2, Line3, Line4, Line5, Main, Plate};
        match (view.is_list(), self) {
            (true, Preset::Lean) => vec![(Line1, vec![Name, Badges, Spacer, Time]), (Line2, vec![Summary])],
            (true, Preset::Balanced) => vec![(Line1, vec![Name, Badges, Review, Questions, Spacer, Time]), (Line2, vec![Summary]),
                (Line3, vec![Machine, Branch, Sync, Diff])],
            (true, Preset::Full) => vec![(Line1, vec![Number, Name, NoTerminal, Badges, Review, Questions, Spacer, Account, Time]), (Line2, vec![Summary]),
                (Line3, vec![Machine, Repo, Folder, Branch, Sync, Diff, Dirty]), (Line4, vec![Model, ContextPercent, Cost, Plan, WorkingTime, Waiting, Queue]),
                (Line5, vec![Group, Engine, Orphan, Children, Loop, Ports, Limit])],
            (false, Preset::Lean) => vec![(Main, vec![Name]), (Below, vec![Summary]), (Plate, vec![Account])],
            (false, Preset::Balanced) => vec![(Main, vec![Name, Review]), (Below, vec![Folder, Branch, Sync, Badges]), (Plate, vec![Machine, Account])],
            // Sob o nome cabem quatro: os avisos ficam na linha do nome.
            (false, Preset::Full) => vec![(Main, vec![Number, Name, NoTerminal, Badges, Questions, Review]), (Below, vec![Folder, Branch, Sync, Summary]),
                (Plate, vec![Machine, Account])],
        }
    }
}

fn below_full() -> Vec<Item> { vec![Item::Folder(LabelLook::IconAndName), Item::Branch(LabelLook::IconAndName), Item::Sync] }

impl ViewLayout {
    fn sidebar_default() -> Self {
        use Item::*;
        let line1 = vec![Number, Name, NoTerminal, Badges, Group, Review, Questions, Spacer, Account(AccountLook::DotAndName), Time(TimeLook::Short)];
        let line3 = vec![Orphan, Engine, Machine(LabelLook::IconAndName), Folder(LabelLook::IconAndName), Branch(LabelLook::IconAndName), Sync, Diff];
        Self { slots: vec![(Slot::Line1, line1), (Slot::Line2, vec![Summary(SummaryLook::OneLine)]), (Slot::Line3, line3), (Slot::Hidden, [vec![ContextPercent], newer()].concat())],
            mark: MarkSize::Large, state: StateShow::Auto, ring: false, height: Height::Fit, group_lines: GroupLines::Tree, options: RowOptions::for_view(View::Sidebar), own: None }
    }

    fn conversations_default() -> Self {
        let mut layout = Self::sidebar_default();
        layout.apply_preset(View::Conversations, Preset::Balanced);
        layout
    }

    fn tabs_default(full: bool) -> Self {
        use Item::*;
        let mut main = vec![Number, Name];
        if full { main.push(NoTerminal); }
        main.extend([Badges, Review, Questions]);
        let mut hidden = [vec![Group, Time(TimeLook::Short), Summary(SummaryLook::OneLine), Orphan, Engine, Diff, ContextPercent], newer()].concat();
        let below = if full { below_full() } else { hidden.splice(0..0, [NoTerminal].into_iter().chain(below_full())); vec![] };
        Self { slots: vec![(Slot::Main, main), (Slot::Below, below), (Slot::Plate, vec![Machine(LabelLook::IconAndName), Account(AccountLook::DotAndName)]),
            (Slot::Hidden, hidden)], mark: MarkSize::Large, state: StateShow::Auto, ring: true, height: Height::Fit, group_lines: GroupLines::Strip,
            options: RowOptions::default(), own: None }
    }

    pub fn items(&self, slot: Slot) -> &[Item] {
        self.slots.iter().find(|(s, _)| *s == slot).map_or(&[], |(_, items)| items.as_slice())
    }

    /// Só a cópia para desenho muda. Uma ordem escolhida à mão ganha do tema.
    pub(crate) fn signals_below_name(&self, view: View) -> Option<Self> {
        let factory = match view {
            View::Sidebar => Self::sidebar_default(),
            View::Conversations => Self::conversations_default(),
            View::Tabs => return None,
        };
        for slot in [Slot::Line1, Slot::Line3] {
            if self.items(slot).iter().map(|i| i.kind()).ne(factory.items(slot).iter().map(|i| i.kind())) { return None; }
        }
        let mut copy = self.clone();
        let signals = |item: &Item| matches!(item, Item::Group | Item::Review);
        copy.slot_mut(Slot::Line1)?.retain(|item| !signals(item));
        copy.slot_mut(Slot::Line3)?.extend(self.items(Slot::Line1).iter().filter(|i| signals(i)).copied());
        Some(copy)
    }

    fn slot_mut(&mut self, slot: Slot) -> Option<&mut Vec<Item>> {
        self.slots.iter_mut().find(|(s, _)| *s == slot).map(|(_, items)| items)
    }

    /// Onde está a peça agora.
    pub fn find(&self, kind: ItemKind) -> Option<(Slot, usize)> {
        self.slots.iter().find_map(|(slot, items)| items.iter().position(|i| i.kind() == kind).map(|at| (*slot, at)))
    }

    /// A pessoa tirou a peça do lugar ou do jeito de fábrica: o que enxuga a linha não a esconde.
    pub fn picked(&self, view: View, kind: ItemKind) -> bool {
        let factory = match view {
            View::Sidebar => Self::sidebar_default(),
            View::Conversations => Self::conversations_default(),
            // Na aba Completa outra peça de fábrica acompanha esta sob o nome; sozinha ali, foi a pessoa que a pôs.
            View::Tabs => {
                let full = Self::tabs_default(true);
                let beside = full.items(Slot::Below).iter().any(|i| i.kind() != kind && self.find(i.kind()).is_some_and(|(slot, _)| slot == Slot::Below));
                if beside { full } else { Self::tabs_default(false) }
            }
        };
        let place = |layout: &Self| layout.find(kind).map(|(slot, at)| (slot, layout.items(slot)[at]));
        place(self) != place(&factory) || self.reordered(&factory, kind)
    }

    /// A peça trocou de lado com uma vizinha de fábrica da mesma linha. Só o índice não diz: a peça nova posta antes o muda.
    fn reordered(&self, factory: &Self, kind: ItemKind) -> bool {
        let (Some((slot, at)), Some((_, from))) = (self.find(kind), factory.find(kind)) else { return false };
        factory.items(slot).iter().enumerate().filter(|(_, i)| i.kind() != kind && **i != Item::Spacer)
            .any(|(n, i)| self.items(slot).iter().position(|p| p.kind() == i.kind()).is_some_and(|now| (now < at) != (n < from)))
    }

    pub fn move_item(&mut self, from: (Slot, usize), to: (Slot, usize)) -> Result<ItemKind, Refusal> {
        let item = *self.items(from.0).get(from.1).ok_or(Refusal::UnknownSlot)?;
        if self.slot_mut(to.0).is_none() { return Err(Refusal::UnknownSlot); }
        if item == Item::Name && to.0 == Slot::Hidden { return Err(Refusal::NameAlwaysShows); }
        if item == Item::Name && matches!(to.0, Slot::Plate | Slot::Below) { return Err(Refusal::NameStaysInTab); }
        // A plaquinha mede 12 px de altura: só cabem a máquina e a conta.
        if to.0 == Slot::Plate && !matches!(item.kind(), ItemKind::Machine | ItemKind::Account) { return Err(Refusal::PlateTakesMachineAndAccount); }
        if from.0 != to.0 && !matches!(item, Item::Name | Item::Spacer) && counted(self.items(to.0)) >= to.0.capacity() { return Err(Refusal::LineFull(to.0.capacity())); }
        self.slot_mut(from.0).expect("conferida acima").remove(from.1);
        // Espaço guardado não serve para nada: sai de vez.
        if item == Item::Spacer && to.0 == Slot::Hidden { return Ok(ItemKind::Spacer); }
        let target = self.slot_mut(to.0).expect("conferida acima");
        let at = if from.0 == to.0 && from.1 < to.1 { to.1 - 1 } else { to.1 };
        target.insert(at.min(target.len()), item);
        Ok(item.kind())
    }

    /// Troca o jeito da peça no lugar; outro tipo de peça não entra por aqui.
    pub fn set_item(&mut self, at: (Slot, usize), item: Item) -> Option<ItemKind> {
        let current = self.slot_mut(at.0)?.get_mut(at.1)?;
        if current.kind() != item.kind() { return None; }
        *current = item;
        Some(item.kind())
    }

    pub fn add_spacer(&mut self, slot: Slot) {
        if slot == Slot::Hidden { return; }
        if let Some(items) = self.slot_mut(slot) { items.push(Item::Spacer); }
    }

    pub fn remove_spacer(&mut self, at: (Slot, usize)) {
        if let Some(items) = self.slot_mut(at.0) && items.get(at.1) == Some(&Item::Spacer) { items.remove(at.1); }
    }

    /// Acrescenta a próxima linha da barra lateral; `None` quando já tem todas.
    pub fn add_line(&mut self) -> Option<Slot> {
        let next = EXTRA_LINES.into_iter().find(|line| self.slot_mut(*line).is_none())?;
        // Na ordem da releitura: antes da linha extra que vem depois dela, senão antes de Ocultos.
        let after: Vec<Slot> = EXTRA_LINES.into_iter().skip_while(|l| *l != next).skip(1).collect();
        let at = self.slots.iter().position(|(s, _)| after.contains(s) || *s == Slot::Hidden).unwrap_or(self.slots.len());
        self.slots.insert(at, (next, Vec::new()));
        Some(next)
    }

    /// Tira uma linha acrescentada; o que estava nela vai para Ocultos.
    pub fn remove_line(&mut self, line: Slot) {
        if !EXTRA_LINES.contains(&line) { return; }
        let Some(at) = self.slots.iter().position(|(s, _)| *s == line) else { return };
        let (_, items) = self.slots.remove(at);
        let (name, kept): (Vec<Item>, Vec<Item>) = items.into_iter().filter(|i| *i != Item::Spacer).partition(|i| *i == Item::Name);
        // O nome nunca some: volta para o começo da linha 1.
        if let Some(line1) = self.slot_mut(Slot::Line1) { for item in name { line1.insert(0, item); } }
        if let Some(hidden) = self.slot_mut(Slot::Hidden) { hidden.extend(kept); }
    }

    /// A linha onde a peça está à vista; `None` em Ocultos.
    pub fn shown_in(&self, kind: ItemKind) -> Option<Slot> { self.find(kind).map(|(slot, _)| slot).filter(|slot| *slot != Slot::Hidden) }

    /// Põe a peça em `slot` no jeito em que está: na linha do nome, antes do espaço que empurra a conta e o tempo para o fim.
    pub fn place(&mut self, kind: ItemKind, slot: Slot) -> Result<ItemKind, Refusal> {
        let from = self.find(kind).ok_or(Refusal::UnknownSlot)?;
        if from.0 == slot { return Ok(kind); }
        let items = self.items(slot);
        let end = items.len();
        let at = if matches!(kind, ItemKind::Account | ItemKind::Time) || !items.contains(&Item::Name) { end }
            else { items.iter().position(|i| *i == Item::Spacer).unwrap_or(end) };
        self.move_item(from, (slot, at))
    }

    /// Liga ou desliga a peça: ligada, vai para a linha de costume dela ou, cheia, para a primeira com lugar.
    pub fn show(&mut self, view: View, kind: ItemKind, on: bool) -> Result<ItemKind, Refusal> {
        if !on { return self.place(kind, Slot::Hidden); }
        if self.shown_in(kind).is_some() { return Ok(kind); }
        use ItemKind::*;
        let home: &[Slot] = match (view, kind) {
            (View::Tabs, Machine | Account) => &[Slot::Plate, Slot::Below, Slot::Main],
            (View::Tabs, _) => &[Slot::Below, Slot::Main],
            (_, Number | NoTerminal | Badges | Group | Review | Questions | Account | Time) => &[Slot::Line1, Slot::Line3, Slot::Line2, Slot::Line4, Slot::Line5],
            (_, Summary) => &[Slot::Line2, Slot::Line3, Slot::Line4, Slot::Line5],
            _ => &[Slot::Line3, Slot::Line4, Slot::Line5, Slot::Line2],
        };
        if let Some(kind) = home.iter().find_map(|slot| self.place(kind, *slot).ok()) { return Ok(kind); }
        // Com as linhas todas cheias, a lista ganha mais uma em vez de recusar.
        match view.is_list().then(|| self.add_line()).flatten() {
            Some(slot) => self.place(kind, slot),
            None => Err(Refusal::LineFull(home[0].capacity())),
        }
    }

    pub fn apply_preset(&mut self, view: View, preset: Preset) {
        let lanes = preset.lanes(view);
        let mut pieces: Vec<Item> = std::mem::take(&mut self.slots).into_iter().flat_map(|(_, items)| items).filter(|i| *i != Item::Spacer).collect();
        self.slots = lanes.into_iter().map(|(slot, kinds)| (slot, kinds.into_iter().map(|kind| match pieces.iter().position(|i| i.kind() == kind) {
            Some(at) => pieces.remove(at),
            None => kind.first(),
        }).collect())).collect();
        self.slots.push((Slot::Hidden, pieces));
        self.normalize(view);
    }

    pub fn has_own_rows(&self) -> bool { self.own.is_some() }

    /// O modelo que as linhas de agora repetem; `None` quando a pessoa montou o próprio.
    pub fn preset(&self, view: View) -> Option<Preset> {
        let kinds = |items: &[Item]| items.iter().map(|i| i.kind()).collect::<Vec<_>>();
        let shown: Vec<(Slot, Vec<ItemKind>)> = self.slots.iter().filter(|(slot, items)| *slot != Slot::Hidden && !items.is_empty())
            .map(|(slot, items)| (*slot, kinds(items))).collect();
        Preset::ALL.into_iter().find(|preset| preset.lanes(view) == shown)
    }

    pub fn below_visible(&self) -> bool { self.items(Slot::Below).iter().any(|i| *i != Item::Spacer) }

    /// As faixas à vista com as peças que têm dado nesta linha; `Same` guarda a faixa vazia para a altura não mudar.
    pub fn visible(&self, has: impl Fn(Item) -> bool) -> Vec<(Slot, Vec<Item>)> {
        self.slots.iter().filter(|(slot, _)| *slot != Slot::Hidden).filter_map(|(slot, items)| {
            let shown: Vec<Item> = items.iter().copied().filter(|i| *i == Item::Spacer || has(*i)).collect();
            let empty = shown.iter().all(|i| *i == Item::Spacer);
            match (empty, self.height) {
                (false, _) => Some((*slot, shown)),
                (true, Height::Same) => Some((*slot, Vec::new())),
                (true, Height::Fit) => None,
            }
        }).collect()
    }

    /// Conserta o que veio do arquivo: faixas da vista na ordem, uma de cada peça, nome à vista, o que faltar em Ocultos.
    fn normalize(&mut self, view: View) {
        let extra: Vec<Slot> = if view.is_list() { EXTRA_LINES.into_iter().filter(|l| self.slots.iter().any(|(s, _)| s == l)).collect() } else { Vec::new() };
        let mut slots: Vec<(Slot, Vec<Item>)> = view.slots().iter().filter(|s| **s != Slot::Hidden).chain(extra.iter()).chain([Slot::Hidden].iter())
            .map(|s| (*s, Vec::new())).collect();
        let mut seen = std::collections::HashSet::new();
        for (slot, items) in std::mem::take(&mut self.slots) {
            let Some((_, target)) = slots.iter_mut().find(|(s, _)| *s == slot) else { continue };
            for item in items {
                if item == Item::Spacer { if !matches!(slot, Slot::Hidden | Slot::Plate) { target.push(item); } continue; }
                if !seen.insert(item.kind()) { continue; }
                target.push(item);
            }
        }
        let first = view.slots()[0];
        if let Some((slot, at)) = slots.iter().find_map(|(s, items)| items.iter().position(|i| *i == Item::Name).map(|at| (*s, at)))
            && matches!(slot, Slot::Hidden | Slot::Plate | Slot::Below) {
            slots.iter_mut().find(|(s, _)| *s == slot).expect("achada acima").1.remove(at);
            slots[0].1.insert(0, Item::Name);
        } else if !seen.contains(&ItemKind::Name) {
            slots.iter_mut().find(|(s, _)| *s == first).expect("primeira faixa").1.insert(0, Item::Name);
            seen.insert(ItemKind::Name);
        }
        let mut strays: Vec<Item> = slots.iter_mut().find(|(s, _)| *s == Slot::Plate).map(|(_, items)| {
            let (keep, out) = std::mem::take(items).into_iter().partition(|i| matches!(i.kind(), ItemKind::Machine | ItemKind::Account));
            *items = keep;
            out
        }).unwrap_or_default();
        // Arquivo editado à mão com linha lotada: o que passa do limite vai para Ocultos.
        for (slot, items) in slots.iter_mut().filter(|(s, _)| *s != Slot::Hidden) {
            let mut seen = 0;
            items.retain(|i| { if matches!(i, Item::Name | Item::Spacer) { return true; } seen += 1; if seen > slot.capacity() { strays.push(*i); false } else { true } });
        }
        let hidden = &mut slots.iter_mut().find(|(s, _)| *s == Slot::Hidden).expect("toda vista tem Ocultos").1;
        hidden.extend(strays);
        hidden.extend(ItemKind::ALL.iter().filter(|k| **k != ItemKind::Spacer && !seen.contains(k)).map(|k| k.first()));
        self.slots = slots;
    }

    /// Leitura tolerante: peça, faixa ou valor desconhecidos ficam de fora em vez de perder o arquivo inteiro.
    fn read_slots(value: &Value) -> Option<Vec<(Slot, Vec<Item>)>> {
        value.get("slots").and_then(Value::as_array).map(|slots| slots.iter().filter_map(|pair| {
            let pair = pair.as_array()?;
            let slot: Slot = serde_json::from_value(pair.first()?.clone()).ok()?;
            let items = pair.get(1)?.as_array()?.iter().filter_map(|i| serde_json::from_value::<Item>(i.clone()).ok()).collect();
            Some((slot, items))
        }).collect())
    }

    fn from_value(value: &Value, view: View, fallback: &ViewLayout) -> Self {
        let slots = Self::read_slots(value).unwrap_or_else(|| fallback.slots.clone());
        let own = value.get("own").and_then(|saved| {
            let slots = Self::read_slots(saved)?;
            if !slots.iter().any(|(slot, items)| items.contains(&Item::Name)
                && (view.slots().contains(slot) || view.is_list() && EXTRA_LINES.contains(slot))) { return None; }
            Some(OwnRows { slots, below: pick(saved, "below") })
        });
        let mut layout = Self { slots, own, mark: pick(value, "mark").unwrap_or(fallback.mark), state: pick(value, "state").unwrap_or(fallback.state),
            ring: pick(value, "ring").unwrap_or(fallback.ring), height: pick(value, "height").unwrap_or(fallback.height),
            group_lines: pick(value, "group_lines").unwrap_or(fallback.group_lines), options: RowOptions::read(value.get("options"), view) };
        layout.normalize(view);
        layout
    }
}

impl RowLayout {
    pub fn default_for(tabs_full: bool) -> Self {
        Self { sidebar: ViewLayout::sidebar_default(), conversations: ViewLayout::conversations_default(), tabs: ViewLayout::tabs_default(tabs_full), tabs_below_saved: None }
    }

    pub fn view(&self, view: View) -> &ViewLayout {
        match view { View::Sidebar => &self.sidebar, View::Conversations => &self.conversations, View::Tabs => &self.tabs }
    }
    pub fn view_mut(&mut self, view: View) -> &mut ViewLayout {
        match view { View::Sidebar => &mut self.sidebar, View::Conversations => &mut self.conversations, View::Tabs => &mut self.tabs }
    }

    /// Liga ou desliga uma opção; a que a vista não oferece fica como está e devolve `false`.
    pub fn set_option(&mut self, view: View, option: RowOption, on: bool) -> bool {
        if !RowOption::offered(view).contains(&option) { return false; }
        *self.view_mut(view).options.field(option) = on;
        true
    }

    /// "Ligar tudo": as melhorias de cada vista (`RowOption::enabled_together`).
    pub fn enable_all_options(&mut self) {
        for view in View::ALL {
            for option in RowOption::enabled_together(view) { self.set_option(view, option, true); }
        }
    }

    /// A altura da aba não muda o modelo. Só recompõe a linha se as peças ainda estiverem guardadas.
    pub fn active_preset(&self, view: View) -> Option<Preset> {
        if view == View::Tabs && !self.tabs.below_visible()
            && let Some(below) = &self.tabs_below_saved
            && below.iter().all(|item| *item == Item::Spacer || self.tabs.shown_in(item.kind()).is_none()) {
            let mut full = self.clone();
            full.tabs_full();
            return full.tabs.preset(view);
        }
        self.view(view).preset(view)
    }

    /// Passar por vários modelos prontos não substitui o último desenho da pessoa.
    pub fn choose_preset(&mut self, view: View, choice: Option<Preset>) -> bool {
        let current = self.active_preset(view);
        if current == choice { return false; }
        if let Some(preset) = choice {
            let below = if view == View::Tabs { self.tabs_below_saved.take() } else { None };
            if current.is_none() {
                let layout = self.view_mut(view);
                layout.own = Some(OwnRows { slots: layout.slots.clone(), below });
            }
            self.view_mut(view).apply_preset(view, preset);
        } else {
            let layout = self.view_mut(view);
            let Some(OwnRows { mut slots, below }) = layout.own.take() else { return false; };
            // Uma peça pode ter mudado de ícone ou formato enquanto outro modelo estava ativo.
            for item in slots.iter_mut().flat_map(|(_, items)| items) {
                if let Some((slot, index)) = layout.find(item.kind()) { *item = layout.items(slot)[index]; }
            }
            layout.slots = slots;
            layout.normalize(view);
            if view == View::Tabs { self.tabs_below_saved = below; }
        }
        true
    }

    /// Voltar ao padrão só da vista aberta; as abas voltam na altura em que estão, e as Conversas, na densidade.
    pub fn reset(&mut self, view: View) {
        match view {
            View::Sidebar => self.sidebar = ViewLayout::sidebar_default(),
            View::Conversations => self.conversations = ViewLayout { options: RowOptions { row_compact: self.conversations.options.row_compact,
                ..RowOptions::for_view(view) }, ..ViewLayout::conversations_default() },
            View::Tabs => { self.tabs = ViewLayout::tabs_default(self.tabs.below_visible()); self.tabs_below_saved = None; }
        }
    }

    /// Compacta: o que estava sob o nome vai a Ocultos, guardado para a Completa devolver.
    pub fn tabs_compact(&mut self) {
        // Guardada inteira, com os espaços: a Completa devolve a faixa como estava.
        let mut kept = self.tabs.slot_mut(Slot::Below).map(std::mem::take).unwrap_or_default();
        // A marca de sem terminal só existia na Completa: na Compacta ela sai da aba junto da linha de baixo.
        if let Some(main) = self.tabs.slot_mut(Slot::Main) && let Some(at) = main.iter().position(|i| *i == Item::NoTerminal) {
            kept.push(main.remove(at));
        }
        if kept.iter().all(|i| *i == Item::Spacer) { return; }
        if let Some(hidden) = self.tabs.slot_mut(Slot::Hidden) { hidden.extend(kept.iter().copied().filter(|i| *i != Item::Spacer)); }
        self.tabs_below_saved = Some(kept);
    }

    /// Completa: volta o que estava, ou o padrão, tirando as peças de onde estiverem.
    pub fn tabs_full(&mut self) {
        if self.tabs.below_visible() { return; }
        let mut wanted = self.tabs_below_saved.take().map(valid_saved).filter(|s| s.iter().any(|i| *i != Item::Spacer))
            .unwrap_or_else(|| [below_full(), vec![Item::NoTerminal]].concat());
        // A linha guardada ou a de fábrica decide a ordem. A peça de hoje traz o último formato escolhido.
        for item in wanted.iter_mut().filter(|i| **i != Item::Spacer) {
            if let Some((slot, at)) = self.tabs.find(item.kind()) { *item = self.tabs.slot_mut(slot).expect("achada").remove(at); }
        }
        let (terminal, below): (Vec<Item>, Vec<Item>) = wanted.into_iter().partition(|i| *i == Item::NoTerminal);
        if let Some(slot) = self.tabs.slot_mut(Slot::Below) { *slot = below; }
        for item in terminal {
            let room = counted(self.tabs.items(Slot::Main)) < Slot::Main.capacity();
            let target = if room { Slot::Main } else { Slot::Hidden };
            let at = if room { self.tabs.items(Slot::Main).iter().position(|i| *i == Item::Name).map_or(0, |n| n + 1) } else { usize::MAX };
            if let Some(slot) = self.tabs.slot_mut(target) { slot.insert(at.min(slot.len()), item); }
        }
    }

    /// A Compacta/Completa da Aparência (`tabs_full`) manda na faixa sob o nome quando as duas discordam.
    pub fn align_tabs(&mut self, tabs_full: bool) {
        if self.tabs.below_visible() == tabs_full { return; }
        if tabs_full { self.tabs_full() } else { self.tabs_compact() }
    }

    /// O que a Aparência guarda manda aqui: a Compacta/Completa das abas e a densidade das Conversas.
    pub fn align(&mut self, tabs_full: bool, conversations_compact: bool) {
        self.align_tabs(tabs_full);
        self.conversations.options.row_compact = conversations_compact;
    }

    fn from_value(value: &Value, tabs_full: bool) -> Self {
        let fallback = Self::default_for(tabs_full);
        let view = |key: &str, v: View, f: &ViewLayout| value.get(key).map_or_else(|| f.clone(), |x| ViewLayout::from_value(x, v, f));
        let saved = value.get("tabs_below_saved").and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|i| serde_json::from_value::<Item>(i.clone()).ok()).collect());
        // Arquivo de antes da vista Conversas: ela começa igual à barra lateral que a pessoa montou.
        let sidebar = view("sidebar", View::Sidebar, &fallback.sidebar);
        let conversations = value.get("conversations").map_or_else(|| sidebar.clone(), |x| ViewLayout::from_value(x, View::Conversations, &fallback.conversations));
        let mut layout = Self { sidebar, conversations,
            tabs: view("tabs", View::Tabs, &fallback.tabs), tabs_below_saved: saved };
        layout.align_tabs(tabs_full);
        layout
    }
}

impl RowLayout {
    /// O que a pessoa vê igual: as faixas à vista e as escolhas fixas; a ordem de Ocultos e o guardado da Compacta não contam.
    pub fn looks_like(&self, other: &Self) -> bool {
        let seen = |v: &ViewLayout| (v.slots.iter().filter(|(s, _)| *s != Slot::Hidden).cloned().collect::<Vec<_>>(), v.mark, v.state, v.ring, v.height, v.group_lines, v.options);
        View::ALL.into_iter().all(|view| seen(self.view(view)) == seen(other.view(view)))
    }

    /// O retrato do layout para a telemetria: onde cada peça está e as escolhas fixas, com os nomes da lista do servidor.
    pub fn telemetry(&self, tabs_full: bool) -> Vec<(String, &'static str)> {
        let slot = |s: Slot| match s {
            Slot::Line1 => "line1", Slot::Line2 => "line2", Slot::Line3 => "line3", Slot::Line4 => "line4", Slot::Line5 => "line5",
            Slot::Main => "main", Slot::Below => "below", Slot::Plate => "plate", Slot::Hidden => "hidden",
        };
        // A densidade das Conversas é da Aparência e tem o retrato dela (`sidebar_compact`).
        let mut factory = Self::default_for(tabs_full);
        factory.conversations.options.row_compact = self.conversations.options.row_compact;
        let mut out = vec![("row_layout".to_owned(), if self.looks_like(&factory) { "default" } else { "custom" })];
        for (name, which) in [("sidebar", View::Sidebar), ("conversations", View::Conversations), ("tabs", View::Tabs)] {
            let view = self.view(which);
            if which.is_list() {
                out.push((format!("row_{name}_lines"), match EXTRA_LINES.iter().filter(|l| view.slots.iter().any(|(s, _)| s == *l)).count() {
                    0 => "base", 1 => "plus_one", _ => "plus_two" }));
                out.push((format!("row_{name}_group_lines"), match view.group_lines { GroupLines::Tree => "tree", GroupLines::Strip => "strip", GroupLines::None => "none" }));
            }
            out.push((format!("row_{name}_mark"), match view.mark { MarkSize::Large => "large", MarkSize::Small => "small", MarkSize::None => "none" }));
            out.push((format!("row_{name}_state"), match view.state { StateShow::Auto => "auto", StateShow::BadgeOnMark => "badge", StateShow::IconAtEnd => "end", StateShow::Text => "text" }));
            out.push((format!("row_{name}_ring"), if view.ring { "on" } else { "off" }));
            out.push((format!("row_{name}_height"), match view.height { Height::Fit => "fit", Height::Same => "same" }));
            for kind in ItemKind::ALL.into_iter().filter(|k| !matches!(k, ItemKind::Name | ItemKind::Spacer)) {
                out.push((format!("row_{name}_{}", kind.key()), view.find(kind).map_or("hidden", |(s, _)| slot(s))));
            }
            for option in RowOption::offered(which) {
                out.push((format!("row_{name}_{}", option.key()), if view.options.get(*option) { "on" } else { "off" }));
            }
        }
        out
    }
}

static CURRENT: RwLock<Option<std::sync::Arc<RowLayout>>> = RwLock::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// O layout em uso sem copiar: cada linha e cada aba o leem a cada desenho.
pub fn shared() -> std::sync::Arc<RowLayout> {
    CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone()
        .unwrap_or_else(|| std::sync::Arc::new(RowLayout::default_for(crate::appearance::get().tabs_full)))
}

/// Quantas vezes o layout mudou: quem guarda medida das linhas refaz a conta quando ele sobe.
pub fn generation() -> u64 { GENERATION.load(Ordering::Relaxed) }

/// Uma cópia para editar.
pub fn get() -> RowLayout { (*shared()).clone() }

/// Aplica e devolve a geração para gravar e para a peça piscar.
pub fn set(next: RowLayout, piece: Option<ItemKind>) -> Change {
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(std::sync::Arc::new(next));
    Change { piece, generation: GENERATION.fetch_add(1, Ordering::Relaxed) + 1 }
}

fn path() -> Option<PathBuf> { Some(crate::appearance::dir()?.join("row-layout.json")) }

/// Bloqueante. Sem arquivo é o desenho de sempre; ilegível vai ao log e abre no padrão.
pub fn load(tabs_full: bool) -> RowLayout { path().map_or_else(|| RowLayout::default_for(tabs_full), |p| load_at(&p, tabs_full)) }

fn load_at(path: &Path, tabs_full: bool) -> RowLayout {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return RowLayout::default_for(tabs_full),
        // Sem conseguir ler, o arquivo fica onde está: pode ser só permissão ou um instante.
        Err(e) => {
            crate::log_line(&format!("row_layout: arquivo ilegível em {}: {e}", path.display()));
            UNREADABLE.store(true, Ordering::Relaxed);
            return RowLayout::default_for(tabs_full);
        }
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => RowLayout::from_value(&value, tabs_full),
        Err(e) => {
            // Fica ao lado, com a hora no nome: a próxima gravação não apaga o layout que a pessoa tinha.
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            let bad = path.with_file_name(format!("row-layout.json.bad-{stamp}"));
            let moved = std::fs::rename(path, &bad).map_or_else(|m| format!("não movido: {m}"), |_| bad.display().to_string());
            crate::log_line(&format!("row_layout: {e}; {moved}"));
            RowLayout::default_for(tabs_full)
        }
    }
}

/// O arquivo existe e não se leu: gravar agora apagaria o layout que a pessoa tinha.
static UNREADABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Bloqueante. Só a geração mais nova grava.
pub fn save(generation: u64) -> std::io::Result<()> {
    if UNREADABLE.load(Ordering::Relaxed) {
        return Err(std::io::Error::other("row-layout.json não pôde ser lido; nada foi gravado para não apagá-lo"));
    }
    static WRITTEN: Mutex<u64> = Mutex::new(0);
    let value = get();
    crate::appearance::save_json(path(), generation, &WRITTEN, &value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Item::*;

    fn kinds(items: &[Item]) -> Vec<ItemKind> { items.iter().map(|i| i.kind()).collect() }

    #[test]
    fn conversations_start_as_the_sidebar_of_an_older_file_and_then_keep_their_own() {
        let file = tmp("conv-copy", br#"{"sidebar":{"slots":[["Line1",["Name",{"Time":"Clock"}]],["Line2",["Cost"]]],"mark":"Small","ring":true,"options":{"group_colors":true}}}"#);
        let mut layout = load_at(&file, false);
        assert_eq!(layout.conversations, layout.sidebar, "sem a chave, a vista nova copia a da barra");
        assert!(layout.conversations.options.get(RowOption::GroupColors));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        layout.conversations.show(View::Conversations, ItemKind::Branch, true).unwrap();
        let file = tmp("conv-own", &serde_json::to_vec(&layout).unwrap());
        let read = load_at(&file, false);
        assert_eq!(read, layout);
        assert!(read.conversations.shown_in(ItemKind::Branch).is_some() && read.sidebar.shown_in(ItemKind::Branch).is_none(), "cada vista guarda a sua");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn without_a_file_conversations_start_balanced_and_the_sidebar_stays_as_it_was() {
        let layout = RowLayout::default_for(false);
        assert_eq!(layout.conversations.preset(View::Conversations), Some(Preset::Balanced));
        assert_eq!(layout.sidebar.preset(View::Sidebar), None);
        assert_eq!((layout.sidebar.group_lines, layout.conversations.group_lines), (GroupLines::Tree, GroupLines::Tree));
    }

    #[test]
    fn the_tree_is_on_until_the_person_turns_it_off() {
        let file = tmp("tree-off", br#"{"sidebar":{"group_lines":"Strip","options":{"waiting_on_top":true}},"conversations":{"group_lines":"Cipo"}}"#);
        let read = load_at(&file, false);
        assert_eq!(read.sidebar.group_lines, GroupLines::Strip);
        assert_eq!(read.sidebar.options, RowOptions::for_view(View::Sidebar), "a opção que saiu fica sem efeito no arquivo");
        assert_eq!(read.conversations.group_lines, GroupLines::Tree, "valor desconhecido fica com o de fábrica");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn piece_groups_list_every_piece_once() {
        let listed: Vec<ItemKind> = PIECE_GROUPS.iter().flat_map(|(_, kinds)| kinds.iter().copied()).collect();
        assert_eq!(listed.len(), ItemKind::ALL.len() - 2, "todas menos o nome e o espaço");
        for kind in ItemKind::ALL.into_iter().filter(|k| !matches!(k, ItemKind::Name | ItemKind::Spacer)) {
            assert_eq!(listed.iter().filter(|k| **k == kind).count(), 1, "{kind:?}");
        }
    }

    #[test]
    fn own_rows_survive_multiple_presets_and_a_restart_per_view() {
        let mut layout = RowLayout::default_for(true);
        layout.tabs_compact();
        for view in View::ALL {
            layout.view_mut(view).add_spacer(view.slots()[0]);
        }
        let before = layout.clone();
        for view in View::ALL {
            assert!(layout.choose_preset(view, Some(Preset::Lean)));
            assert!(layout.choose_preset(view, Some(Preset::Full)));
        }
        let mut read = RowLayout::from_value(&serde_json::to_value(layout).unwrap(), true);
        for view in View::ALL {
            assert!(read.choose_preset(view, None));
            assert_eq!(read.view(view).slots, before.view(view).slots);
        }
        assert_eq!(read.tabs_below_saved, before.tabs_below_saved);
        read.tabs_full();
        assert_eq!(read.tabs.items(Slot::Below), below_full());
    }

    #[test]
    fn compacting_a_preset_does_not_overwrite_the_saved_tabs() {
        let mut layout = RowLayout::default_for(true);
        layout.tabs.add_spacer(Slot::Below);
        layout.tabs_compact();
        assert!(layout.choose_preset(View::Tabs, Some(Preset::Balanced)));
        layout.tabs_compact();
        let mut read = RowLayout::from_value(&serde_json::to_value(layout).unwrap(), false);
        assert_eq!(read.active_preset(View::Tabs), Some(Preset::Balanced));
        assert!(read.choose_preset(View::Tabs, Some(Preset::Full)));
        let at = read.tabs.find(ItemKind::Branch).unwrap();
        read.tabs.set_item(at, Branch(LabelLook::IconOnly)).unwrap();
        assert!(read.choose_preset(View::Tabs, None));
        assert!(!read.tabs.below_visible());
        read.tabs_full();
        assert_eq!(read.tabs.items(Slot::Below), [Folder(LabelLook::IconAndName), Branch(LabelLook::IconOnly), Sync, Spacer]);
    }

    #[test]
    fn restoring_the_layout_keeps_new_appearance_choices_and_reset_is_local() {
        let mut layout = RowLayout::default_for(true);
        assert!(!layout.choose_preset(View::Conversations, None));
        layout.choose_preset(View::Sidebar, Some(Preset::Lean));
        layout.choose_preset(View::Tabs, Some(Preset::Lean));
        layout.reset(View::Tabs);
        assert!(!layout.tabs.has_own_rows());
        let at = layout.sidebar.find(ItemKind::Folder).unwrap();
        layout.sidebar.set_item(at, Folder(LabelLook::IconOnly)).unwrap();
        layout.sidebar.state = StateShow::Text;
        assert!(layout.choose_preset(View::Sidebar, None));
        assert_eq!(layout.sidebar.state, StateShow::Text);
        assert!(layout.sidebar.items(Slot::Line3).contains(&Folder(LabelLook::IconOnly)));
    }

    #[test]
    fn presets_fit_keep_every_piece_and_the_look_of_each() {
        for view in View::ALL {
            for preset in Preset::ALL {
                let mut layout = RowLayout::default_for(true).view(view).clone();
                let at = layout.find(ItemKind::Branch).unwrap();
                layout.set_item(at, Branch(LabelLook::IconOnly)).unwrap();
                layout.apply_preset(view, preset);
                assert_eq!(layout.preset(view), Some(preset), "{view:?} {preset:?}: nenhuma linha passa do limite");
                let all: Vec<ItemKind> = layout.slots.iter().flat_map(|(_, i)| kinds(i)).filter(|k| *k != ItemKind::Spacer).collect();
                assert_eq!(all.len(), ItemKind::ALL.len() - 1);
                let (slot, at) = layout.find(ItemKind::Branch).unwrap();
                assert_eq!(layout.items(slot)[at], Branch(LabelLook::IconOnly));
                if preset == Preset::Full && view.is_list() { assert!(layout.items(Slot::Hidden).is_empty(), "Completo mostra tudo"); }
            }
        }
    }

    #[test]
    fn switching_a_piece_keeps_its_look_and_finds_a_line_with_room() {
        let mut s = RowLayout::default_for(false).conversations;
        let at = s.find(ItemKind::Account).unwrap();
        s.set_item(at, Account(AccountLook::DotOnly)).unwrap();
        s.show(View::Conversations, ItemKind::Account, true).unwrap();
        assert_eq!(s.items(Slot::Line1).last(), Some(&Account(AccountLook::DotOnly)), "a conta fica depois do espaço");
        s.show(View::Conversations, ItemKind::Number, true).unwrap();
        let line = kinds(s.items(Slot::Line1));
        let place = |kind| line.iter().position(|k| *k == kind).unwrap();
        assert!(place(ItemKind::Number) < place(ItemKind::Spacer), "o resto fica junto do nome");
        s.show(View::Conversations, ItemKind::Account, false).unwrap();
        assert_eq!(s.shown_in(ItemKind::Account), None);
        for (_, group) in PIECE_GROUPS { for kind in group { s.show(View::Conversations, *kind, true).unwrap(); } }
        assert!(s.items(Slot::Hidden).is_empty(), "ligar tudo abre as linhas que faltarem");
        let mut t = RowLayout::default_for(true).tabs;
        t.show(View::Tabs, ItemKind::Machine, false).unwrap();
        t.show(View::Tabs, ItemKind::Machine, true).unwrap();
        assert_eq!(t.shown_in(ItemKind::Machine), Some(Slot::Plate));
        let refused = PIECE_GROUPS.iter().flat_map(|(_, g)| g.iter()).filter(|k| t.show(View::Tabs, **k, true).is_err()).count();
        assert!(refused > 0, "a aba tem altura fixa: cheia, recusa");
    }

    #[test]
    fn default_matches_today_sidebar() {
        let s = RowLayout::default_for(false).sidebar;
        assert_eq!(s.items(Slot::Line1), [Number, Name, NoTerminal, Badges, Group, Review, Questions, Spacer, Account(AccountLook::DotAndName), Time(TimeLook::Short)]);
        assert_eq!(s.items(Slot::Line2), [Summary(SummaryLook::OneLine)]);
        assert_eq!(s.items(Slot::Line3), [Orphan, Engine, Machine(LabelLook::IconAndName), Folder(LabelLook::IconAndName), Branch(LabelLook::IconAndName), Sync, Diff]);
        assert_eq!(s.items(Slot::Hidden)[0], ContextPercent);
        assert_eq!(s.items(Slot::Hidden).len(), 13, "Contexto e as doze peças novas começam ocultas");
        assert_eq!((s.mark, s.state, s.ring, s.height), (MarkSize::Large, StateShow::Auto, false, Height::Fit));
    }

    #[test]
    fn default_matches_today_tabs_full() {
        let t = RowLayout::default_for(true).tabs;
        assert_eq!(t.items(Slot::Main), [Number, Name, NoTerminal, Badges, Review, Questions]);
        assert_eq!(t.items(Slot::Below), [Folder(LabelLook::IconAndName), Branch(LabelLook::IconAndName), Sync]);
        assert_eq!(t.items(Slot::Plate), [Machine(LabelLook::IconAndName), Account(AccountLook::DotAndName)]);
        assert!(t.ring && t.below_visible());
    }

    #[test]
    fn default_matches_today_tabs_compact() {
        let t = RowLayout::default_for(false).tabs;
        assert_eq!(t.items(Slot::Main), [Number, Name, Badges, Review, Questions]);
        assert!(t.items(Slot::Below).is_empty() && !t.below_visible());
        let hidden = kinds(t.items(Slot::Hidden));
        for kind in [ItemKind::NoTerminal, ItemKind::Folder, ItemKind::Branch, ItemKind::Sync] { assert!(hidden.contains(&kind), "{kind:?} em Ocultos"); }
    }

    #[test]
    fn every_piece_once_per_view() {
        for layout in [RowLayout::default_for(false), RowLayout::default_for(true)] {
            for view in [&layout.sidebar, &layout.conversations, &layout.tabs] {
                let all: Vec<ItemKind> = view.slots.iter().flat_map(|(_, i)| kinds(i)).filter(|k| *k != ItemKind::Spacer).collect();
                assert_eq!(all.len(), ItemKind::ALL.len() - 1, "{all:?}");
            }
        }
    }

    #[test]
    fn move_refuses_name_to_hidden() {
        let mut s = RowLayout::default_for(false).sidebar;
        let before = s.clone();
        assert_eq!(s.move_item((Slot::Line1, 1), (Slot::Hidden, 0)), Err(Refusal::NameAlwaysShows));
        assert_eq!(s, before);
    }

    #[test]
    fn move_refuses_name_to_plate() {
        let mut t = RowLayout::default_for(true).tabs;
        assert_eq!(t.move_item((Slot::Main, 1), (Slot::Plate, 0)), Err(Refusal::NameStaysInTab));
    }

    #[test]
    fn name_stays_in_the_tab_and_plate_takes_machine_and_account() {
        let mut t = RowLayout::default_for(true).tabs;
        assert_eq!(t.move_item((Slot::Main, 1), (Slot::Below, 0)), Err(Refusal::NameStaysInTab));
        assert_eq!(t.move_item((Slot::Main, 0), (Slot::Plate, 0)), Err(Refusal::PlateTakesMachineAndAccount));
        assert_eq!(t.move_item((Slot::Below, 0), (Slot::Plate, 0)), Err(Refusal::PlateTakesMachineAndAccount));
        let file = tmp("plate", br#"{"tabs":{"slots":[["Main",["Number"]],["Below",["Name"]],["Plate",["Engine","Spacer",{"Account":"DotOnly"}]]]}}"#);
        let t = load_at(&file, false).tabs;
        assert_eq!(t.items(Slot::Main), [Name, Number]);
        assert_eq!(t.items(Slot::Plate), [Account(AccountLook::DotOnly)]);
        assert!(t.items(Slot::Hidden).contains(&Engine));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_piece_counts_as_picked_only_out_of_its_factory_place_or_look() {
        let mut s = RowLayout::default_for(true).sidebar;
        assert!(!s.picked(View::Sidebar, ItemKind::Branch));
        let at = s.find(ItemKind::Branch).unwrap();
        s.set_item(at, Branch(LabelLook::NameOnly)).unwrap();
        assert!(s.picked(View::Sidebar, ItemKind::Branch), "outro jeito");
        s.set_item(at, Branch(LabelLook::IconAndName)).unwrap();
        s.move_item((Slot::Line1, 0), (Slot::Hidden, 0)).unwrap();
        s.move_item(at, (Slot::Line1, 1)).unwrap();
        assert!(s.picked(View::Sidebar, ItemKind::Branch), "outra linha");
        assert!(!RowLayout::default_for(true).conversations.picked(View::Conversations, ItemKind::Branch), "Conversas de fábrica");
        for full in [true, false] { assert!(!RowLayout::default_for(full).tabs.picked(View::Tabs, ItemKind::Branch), "aba de fábrica: {full}"); }
        let mut compact = RowLayout::default_for(false).tabs;
        let hidden = compact.find(ItemKind::Branch).unwrap();
        compact.move_item(hidden, (Slot::Below, 0)).unwrap();
        assert!(compact.picked(View::Tabs, ItemKind::Branch), "posta sob o nome da aba compacta");
        let mut full = RowLayout::default_for(true).tabs;
        let folder = full.find(ItemKind::Folder).unwrap();
        full.set_item(folder, Folder(LabelLook::NameOnly)).unwrap();
        assert!(!full.picked(View::Tabs, ItemKind::Branch), "mexer noutra peça não escolhe a branch");
        let mut s = RowLayout::default_for(true).sidebar;
        let (slot, _) = s.find(ItemKind::Branch).unwrap();
        // A linha cabe cinco: a última sai para o Repositório entrar na frente.
        s.move_item((slot, s.items(slot).len() - 1), (Slot::Hidden, 0)).unwrap();
        let repo = s.find(ItemKind::Repo).unwrap();
        s.move_item(repo, (slot, 0)).unwrap();
        assert!(!s.picked(View::Sidebar, ItemKind::Branch), "peça nova antes dela não a moveu");
        let at = s.find(ItemKind::Branch).unwrap();
        s.move_item(at, (slot, 0)).unwrap();
        assert!(s.picked(View::Sidebar, ItemKind::Branch), "outra posição na mesma linha");
    }

    #[test]
    fn telemetry_covers_every_piece_once_per_view() {
        let values = RowLayout::default_for(false).telemetry(false);
        let options: usize = View::ALL.into_iter().map(|v| RowOption::offered(v).len()).sum();
        assert_eq!(values.len(), 1 + 2 * 2 + View::ALL.len() * (4 + ItemKind::ALL.len() - 2) + options);
        assert!(values.contains(&("row_conversations_group_lines".into(), "tree")) && values.contains(&("row_conversations_summary".into(), "line2")));
        assert!(values.contains(&("row_layout".into(), "default")) && values.contains(&("row_sidebar_lines".into(), "base")));
        assert!(values.contains(&("row_tabs_folder".into(), "hidden")), "Compacta: pasta oculta na aba");
        assert!(values.contains(&("row_sidebar_group_colors".into(), "off")) && values.contains(&("row_tabs_current_tool".into(), "off")));
        assert!(!values.iter().any(|(k, _)| k == "row_tabs_row_compact"), "a aba não oferece a lista compacta");
    }

    #[test]
    fn row_options_have_shared_texts() {
        for dict in [include_str!("../../messages/pt.json"), include_str!("../../messages/en.json")] {
            let dict: serde_json::Map<String, Value> = serde_json::from_str(dict).unwrap();
            for option in RowOption::ALL {
                for key in [format!("row_option_{}", option.key()), format!("row_option_{}_hint", option.key())] {
                    assert!(dict.contains_key(&key), "{key}");
                }
            }
        }
    }

    #[test]
    fn waiting_fill_defaults_to_lists_and_respects_an_explicit_choice() {
        let layout = RowLayout::default_for(false);
        for view in View::ALL {
            for option in RowOption::ALL {
                assert_eq!(layout.view(view).options.get(option), view.is_list() && option == RowOption::RowAskFill);
            }
        }
        let old = serde_json::json!({"sidebar":{"mark":"Small"},"conversations":{"options":{"row_ask_fill":false}}});
        let read = RowLayout::from_value(&old, false);
        assert!(read.sidebar.options.row_ask_fill);
        assert!(!read.conversations.options.row_ask_fill);
        assert!(!read.tabs.options.row_ask_fill);
    }

    #[test]
    fn row_options_round_trip_and_tolerant_read() {
        let mut layout = RowLayout::default_for(false);
        assert!(layout.set_option(View::Sidebar, RowOption::FilterChips, true));
        assert!(layout.set_option(View::Tabs, RowOption::CurrentTool, true));
        let file = tmp("options-round", &serde_json::to_vec(&layout).unwrap());
        let read = load_at(&file, false);
        assert_eq!(read, layout);
        assert!(read.sidebar.options.get(RowOption::FilterChips) && read.tabs.options.get(RowOption::CurrentTool));
        assert!(!read.looks_like(&RowLayout::default_for(false)), "opção ligada muda o que a pessoa vê");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        // Valor torto, chave desconhecida e opção que a aba não oferece ficam desligados; o resto do arquivo vale.
        let file = tmp("options-bad", br#"{"sidebar":{"options":{"group_colors":true,"row_compact":"sim","teleporte":true},"mark":"Small"},"tabs":{"options":{"row_compact":true,"row_ask_fill":true}}}"#);
        let read = load_at(&file, false);
        assert!(read.sidebar.options.get(RowOption::GroupColors));
        assert!(!read.sidebar.options.get(RowOption::RowCompact));
        assert_eq!(read.sidebar.mark, MarkSize::Small);
        assert!(!read.tabs.options.get(RowOption::RowCompact) && read.tabs.options.get(RowOption::RowAskFill));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        let file = tmp("options-wrong", br#"{"sidebar":{"options":[true]}}"#);
        assert_eq!(load_at(&file, false).sidebar.options, RowOptions::for_view(View::Sidebar));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn row_options_set_only_what_the_view_offers_and_enable_all() {
        let mut layout = RowLayout::default_for(true);
        assert!(!layout.set_option(View::Tabs, RowOption::RowCompact, true), "a aba não oferece a compacta");
        assert!(!layout.tabs.options.get(RowOption::RowCompact));
        layout.enable_all_options();
        let hides = [RowOption::HideChildTags, RowOption::HideChildCount];
        for view in [View::Sidebar, View::Tabs] {
            for option in RowOption::ALL {
                let expected = RowOption::offered(view).contains(&option) && !hides.contains(&option);
                assert_eq!(layout.view(view).options.get(option), expected, "{view:?} {option:?}");
            }
        }
        for option in hides {
            assert!(!layout.set_option(View::Sidebar, option, true), "só a aba tem etiqueta e contador de filhas");
            assert!(layout.set_option(View::Tabs, option, true) && layout.tabs.options.get(option));
        }
        assert!(layout.set_option(View::Sidebar, RowOption::GroupColors, false));
        assert!(!layout.sidebar.options.get(RowOption::GroupColors) && layout.tabs.options.get(RowOption::GroupColors), "cada vista guarda a sua");
        layout.reset(View::Sidebar);
        assert_eq!(layout.sidebar.options, RowOptions::for_view(View::Sidebar));
    }

    #[test]
    fn extra_lines_keep_their_order_and_name_survives_removal() {
        let mut s = RowLayout::default_for(false).sidebar;
        s.add_line();
        s.add_line();
        s.remove_line(Slot::Line4);
        assert_eq!(s.add_line(), Some(Slot::Line4));
        let order: Vec<Slot> = s.slots.iter().map(|(slot, _)| *slot).collect();
        assert_eq!(order, [Slot::Line1, Slot::Line2, Slot::Line3, Slot::Line4, Slot::Line5, Slot::Hidden], "como a releitura monta");
        s.move_item((Slot::Line1, 1), (Slot::Line4, 0)).unwrap();
        s.remove_line(Slot::Line4);
        assert_eq!(s.items(Slot::Line1)[0], Name, "o nome volta para a linha 1");
    }

    #[test]
    fn compact_keeps_spacers_and_saved_list_is_checked() {
        let mut layout = RowLayout::default_for(true);
        layout.tabs.add_spacer(Slot::Below);
        let below = layout.tabs.items(Slot::Below).to_vec();
        layout.tabs_compact();
        assert!(!layout.tabs.items(Slot::Hidden).contains(&Spacer));
        layout.tabs_full();
        assert_eq!(layout.tabs.items(Slot::Below), below, "volta com o espaço no lugar");
        layout.tabs_compact();
        layout.tabs_below_saved = Some(vec![Name, Engine, Engine, Model, Plan, Loop, Limit, Dirty]);
        layout.tabs_full();
        assert_eq!(layout.tabs.items(Slot::Below), [Engine, Model, Plan, Loop], "sem nome, sem repetição e até 4");
        assert!(layout.tabs.items(Slot::Main).contains(&Name));
    }

    #[test]
    fn full_line_refuses_and_extra_line_takes_more() {
        let mut s = RowLayout::default_for(false).sidebar;
        assert_eq!(s.move_item((Slot::Hidden, 0), (Slot::Line1, 0)), Err(Refusal::LineFull(8)), "a linha 1 já tem 8 peças além do nome");
        assert_eq!(s.add_line(), Some(Slot::Line4));
        assert_eq!(s.move_item((Slot::Hidden, 0), (Slot::Line4, 0)), Ok(ItemKind::ContextPercent));
        assert_eq!(s.add_line(), Some(Slot::Line5));
        assert_eq!(s.add_line(), None, "duas linhas a mais, no máximo");
        s.remove_line(Slot::Line4);
        assert!(s.items(Slot::Hidden).contains(&ContextPercent), "o que estava na linha tirada volta para Ocultos");
        let mut t = RowLayout::default_for(true).tabs;
        assert_eq!(t.add_line(), Some(Slot::Line4), "o editor só oferece linha nova na barra lateral");
        t.remove_line(Slot::Line4);
    }

    #[test]
    fn extra_line_reads_back_and_crowded_file_spills_to_hidden() {
        let mut layout = RowLayout::default_for(false);
        layout.sidebar.add_line();
        layout.sidebar.move_item((Slot::Hidden, 0), (Slot::Line4, 0)).unwrap();
        let file = tmp("extra", &serde_json::to_vec(&layout).unwrap());
        assert_eq!(load_at(&file, false), layout);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        let file = tmp("crowd", br#"{"tabs":{"slots":[["Main",["Name","Number","Engine","Diff","Sync","Model","Plan","Loop"]]]}}"#);
        let t = load_at(&file, false).tabs;
        assert_eq!(t.items(Slot::Main), [Name, Number, Engine, Diff, Sync, Model]);
        assert!(t.items(Slot::Hidden).contains(&Plan) && t.items(Slot::Hidden).contains(&Loop));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn move_reports_the_piece_and_keeps_one_of_each() {
        let mut s = RowLayout::default_for(false).sidebar;
        assert_eq!(s.move_item((Slot::Line3, 1), (Slot::Line2, 0)), Ok(ItemKind::Engine));
        assert_eq!(s.items(Slot::Line2), [Engine, Summary(SummaryLook::OneLine)]);
        assert!(!s.items(Slot::Line3).contains(&Engine));
        assert_eq!(s.move_item((Slot::Hidden, 0), (Slot::Line2, 9)), Ok(ItemKind::ContextPercent));
        assert_eq!(s.items(Slot::Line2), [Engine, Summary(SummaryLook::OneLine), ContextPercent]);
    }

    #[test]
    fn move_within_a_slot_lands_where_dropped() {
        let mut s = RowLayout::default_for(false).sidebar;
        s.move_item((Slot::Line1, 0), (Slot::Line1, 3)).unwrap();
        assert_eq!(&s.items(Slot::Line1)[..3], [Name, NoTerminal, Number]);
    }

    #[test]
    fn spacer_in_hidden_is_removed() {
        let mut s = RowLayout::default_for(false).sidebar;
        s.move_item((Slot::Line1, 7), (Slot::Hidden, 0)).unwrap();
        assert!(!s.slots.iter().any(|(_, i)| i.contains(&Spacer)));
    }

    #[test]
    fn set_item_changes_only_the_look() {
        let mut s = RowLayout::default_for(false).sidebar;
        assert_eq!(s.set_item((Slot::Line3, 2), Machine(LabelLook::IconOnly)), Some(ItemKind::Machine));
        assert_eq!(s.set_item((Slot::Line3, 2), Folder(LabelLook::IconOnly)), None, "outra peça não entra pelo jeito");
        assert_eq!(s.items(Slot::Line3)[2], Machine(LabelLook::IconOnly));
    }

    fn tmp(name: &str, body: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hangar-row-layout-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("row-layout.json");
        std::fs::write(&file, body).unwrap();
        file
    }

    #[test]
    fn load_drops_unknown_item_and_returns_missing_to_hidden() {
        let file = tmp("unknown", br#"{"sidebar":{"slots":[["Line1",["Name","Teleporte",{"Time":"Clock"}]],["Line2",[]],["Line3",[]],["Hidden",[]]],"mark":"Small"}}"#);
        let s = load_at(&file, false).sidebar;
        assert_eq!(s.items(Slot::Line1), [Name, Time(TimeLook::Clock)]);
        assert_eq!(s.mark, MarkSize::Small);
        assert_eq!(s.items(Slot::Hidden).len(), ItemKind::ALL.len() - 3, "as outras peças voltam em Ocultos");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn load_ignores_slot_of_other_view_and_keeps_name_visible() {
        let file = tmp("other", br#"{"tabs":{"slots":[["Line1",["Number"]],["Plate",["Name"]]]}}"#);
        let t = load_at(&file, false).tabs;
        assert_eq!(t.items(Slot::Main), [Name]);
        assert!(t.items(Slot::Hidden).contains(&Number));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn load_unreadable_keeps_default_and_sets_the_file_aside() {
        let file = tmp("bad", b"{nao e json");
        assert_eq!(load_at(&file, true), RowLayout::default_for(true));
        let aside = std::fs::read_dir(file.parent().unwrap()).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("row-layout.json.bad-")).count();
        assert!(!file.exists() && aside == 1, "o arquivo ruim fica ao lado, fora do caminho da próxima gravação");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn saved_file_reads_back_the_same() {
        let mut layout = RowLayout::default_for(false);
        layout.sidebar.move_item((Slot::Line3, 1), (Slot::Line2, 0)).unwrap();
        layout.tabs.height = Height::Same;
        let file = tmp("round", &serde_json::to_vec(&layout).unwrap());
        assert_eq!(load_at(&file, false), layout);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn tabs_compact_moves_below_and_full_restores_it() {
        let mut layout = RowLayout::default_for(true);
        layout.tabs.move_item((Slot::Hidden, 1), (Slot::Below, 0)).unwrap();
        let below = layout.tabs.items(Slot::Below).to_vec();
        layout.tabs_compact();
        assert!(!layout.tabs.below_visible());
        layout.tabs_full();
        assert_eq!(layout.tabs.items(Slot::Below), below);
        assert!(!kinds(layout.tabs.items(Slot::Hidden)).contains(&ItemKind::Folder), "sem cópia em Ocultos");
    }

    #[test]
    fn compact_and_full_round_trip_matches_today() {
        let mut layout = RowLayout::default_for(true);
        layout.tabs_compact();
        assert!(layout.looks_like(&RowLayout::default_for(false)), "Completa → Compacta = o desenho compacto de sempre");
        layout.tabs_full();
        assert!(layout.looks_like(&RowLayout::default_for(true)), "e volta igual");
        assert_eq!(layout.telemetry(true)[0], ("row_layout".into(), "default"));
    }

    #[test]
    fn restoring_default_compact_tabs_keeps_the_new_branch_format_when_expanded() {
        let mut layout = RowLayout::default_for(false);
        assert!(layout.choose_preset(View::Tabs, Some(Preset::Balanced)));
        let at = layout.tabs.find(ItemKind::Branch).unwrap();
        layout.tabs.set_item(at, Branch(LabelLook::IconOnly)).unwrap();
        assert!(layout.choose_preset(View::Tabs, None));
        layout.tabs_full();
        assert!(layout.tabs.items(Slot::Below).contains(&Branch(LabelLook::IconOnly)));
    }

    #[test]
    fn tabs_full_without_saved_uses_folder_branch_and_sync() {
        let mut layout = RowLayout::default_for(false);
        layout.tabs_full();
        assert_eq!(layout.tabs.items(Slot::Below), [Folder(LabelLook::IconAndName), Branch(LabelLook::IconAndName), Sync]);
        assert_eq!(layout.tabs.items(Slot::Main), [Number, Name, NoTerminal, Badges, Review, Questions], "a Completa traz a marca de sem terminal");
    }

    #[test]
    fn align_follows_appearance() {
        let mut layout = RowLayout::default_for(false);
        layout.align_tabs(true);
        assert!(layout.tabs.below_visible());
        layout.align_tabs(false);
        assert!(!layout.tabs.below_visible());
    }

    #[test]
    fn conversations_density_follows_appearance() {
        let mut layout = RowLayout::default_for(false);
        layout.align(false, true);
        assert!(layout.conversations.options.row_compact && !layout.sidebar.options.row_compact, "a densidade é só das Conversas");
        layout.align(false, false);
        assert!(!layout.conversations.options.row_compact);
    }

    #[test]
    fn visible_skips_empty_lines_on_fit_and_keeps_them_on_same() {
        let mut s = RowLayout::default_for(false).sidebar;
        let only_name = |i: Item| i == Name;
        assert_eq!(s.visible(only_name), vec![(Slot::Line1, vec![Name, Spacer])]);
        s.height = Height::Same;
        assert_eq!(s.visible(only_name), vec![(Slot::Line1, vec![Name, Spacer]), (Slot::Line2, vec![]), (Slot::Line3, vec![])]);
    }
}
