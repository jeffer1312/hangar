import { Cpu, KeyRound, LayoutGrid, MessagesSquare, Monitor, Route, ScrollText, Settings2, Smartphone, Table2, Timer, TriangleAlert, Zap, type LucideIcon } from "lucide-react";

// Cada seção tem cor e ícone próprios: o item da navegação, o título e as barras dela usam a mesma cor.
export type TabId = "overview" | "problems" | "usage" | "speed" | "machines";
// Cada aba mostra só as próprias seções: a página única passava de 300 mil px e escondia o que importa.
export const TABS: { id: TabId; name: string; hue: string; icon: LucideIcon }[] = [
  { id: "overview", name: "Visão geral", hue: "#8b93f0", icon: LayoutGrid },
  { id: "problems", name: "Problemas", hue: "#f2766b", icon: TriangleAlert },
  { id: "usage", name: "Uso", hue: "#45c2a8", icon: MessagesSquare },
  { id: "speed", name: "Velocidade", hue: "#5a9fe8", icon: Timer },
  { id: "machines", name: "Máquinas", hue: "#b48cf0", icon: Monitor },
];

export const SECTIONS: { id: string; name: string; hue: string; icon: LucideIcon; explain: string; tab: TabId }[] = [
  { id: "overview", name: "Visão geral", hue: "#8b93f0", icon: LayoutGrid, explain: "Quantas máquinas e pessoas usam o Hangar, o que mais falhou e quem aceitou mandar dados.", tab: "overview" },
  { id: "problems", name: "Problemas", hue: "#f2766b", icon: TriangleAlert, explain: "O que deu errado para quem usa: ação que falhou, sessão que caiu, app que fechou.", tab: "problems" },
  { id: "log", name: "Log de erros", hue: "#f2a36b", icon: ScrollText, explain: "Linhas de aviso e erro do servidor, limpas na máquina antes de sair.", tab: "problems" },
  { id: "agents", name: "Uso por agente", hue: "#45c2a8", icon: MessagesSquare, explain: "Quem enviou as mensagens, quais agentes as receberam e quantas respostas deram.", tab: "usage" },
  { id: "top", name: "O que mais usam", hue: "#66c7e8", icon: Zap, explain: "Os recursos do app e as ferramentas do Hangar que os agentes mais chamam.", tab: "usage" },
  { id: "effort", name: "Modelo e esforço", hue: "#a8aff3", icon: Cpu, explain: "Com que modelo e esforço as sessões abrem.", tab: "usage" },
  { id: "places", name: "De onde usam", hue: "#e8b45a", icon: Smartphone, explain: "Em que app as pessoas ficam e se as sessões têm terminal.", tab: "usage" },
  { id: "speed", name: "Velocidade", hue: "#5a9fe8", icon: Timer, explain: "Quanto a pessoa espera em cada momento do Hangar. \"Normalmente\" é o tempo de metade das vezes; \"9 em 10\" mostra o tempo das vezes lentas.", tab: "speed" },
  { id: "trail", name: "Caminho de uso", hue: "#b5d65a", icon: Route, explain: "Por onde as pessoas passam no app, passo a passo, só pelo nome de cada ação.", tab: "usage" },
  { id: "machines", name: "Máquinas", hue: "#b48cf0", icon: Monitor, explain: "Versão, sistema e canal de cada máquina, e a saúde do servidor.", tab: "machines" },
  { id: "settings", name: "Como configuram", hue: "#e88ab8", icon: Settings2, explain: "Quantas máquinas escolheram cada opção. Cada app manda o retrato uma vez por dia.", tab: "machines" },
  { id: "connect", name: "Connect", hue: "#e0c97a", icon: KeyRound, explain: "Contas, máquinas e aparelhos do Hangar Connect e as tentativas de entrada. Vem do serviço do Connect, fora dos dados anônimos e sem cruzar com eles.", tab: "machines" },
  { id: "raw", name: "Dados brutos", hue: "#a9a0a4", icon: Table2, explain: "Cada contador como chegou, para conferir um número.", tab: "machines" },
];
export const section = (id: string) => SECTIONS.find(s => s.id === id)!;
// Endereço antigo (#s-log) ou âncora de dentro de uma seção abre a aba que a contém.
export const tabOfHash = (hash: string): TabId | null => {
  const id = hash.replace(/^#/, "");
  if (id === "failure-details") return "problems";
  return SECTIONS.find(s => "s-" + s.id === id)?.tab ?? (TABS.some(t => t.id === id) ? (id as TabId) : null);
};
