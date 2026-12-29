import { Bot, Cpu, HeartPulse, KeyRound, Laptop, LayoutGrid, MessageSquare, MessagesSquare, Monitor, MousePointerClick, Plus, Route, ScrollText, Settings2, Smartphone, Table2, Timer, TriangleAlert, Zap, type LucideIcon } from "lucide-react";

// A cor da seção vale na navegação e nas barras dela.
export type TabId = "overview" | "problems" | "usage" | "speed" | "machines";
// Cada aba agrupa páginas no menu; cada seção é uma página, para nada ficar escondido no fim de uma rolagem.
export const TABS: { id: TabId; name: string; hue: string; icon: LucideIcon }[] = [
  { id: "overview", name: "Início", hue: "#8b93f0", icon: LayoutGrid },
  { id: "problems", name: "Problemas", hue: "#f2766b", icon: TriangleAlert },
  { id: "usage", name: "Uso", hue: "#45c2a8", icon: MessagesSquare },
  { id: "speed", name: "Velocidade", hue: "#5a9fe8", icon: Timer },
  { id: "machines", name: "Máquinas", hue: "#b48cf0", icon: Monitor },
];

// `ask` é a pergunta que a página responde (o título); `menu`, o nome curto da navegação.
export const SECTIONS: { id: string; ask: string; name: string; menu?: string; hue: string; icon: LucideIcon; explain: string; tab: TabId }[] = [
  { id: "overview", ask: "Como está o Hangar?", name: "Visão geral", menu: "Início", hue: "#8b93f0", icon: LayoutGrid, explain: "Quantas máquinas e pessoas usam o Hangar, o que mais falhou e quem aceitou mandar dados. A seta ao lado do número compara os dias já fechados com o mesmo tanto de dias antes.", tab: "overview" },
  { id: "problems", ask: "O que está dando errado?", name: "Falhas", hue: "#f2766b", icon: TriangleAlert, explain: "O que deu errado para quem usa: ação que falhou, sessão que caiu, app que fechou.", tab: "problems" },
  { id: "log", ask: "Do que o servidor reclamou?", name: "Log de erros", menu: "Avisos do servidor", hue: "#f2a36b", icon: ScrollText, explain: "Linhas de aviso e erro do servidor, limpas na máquina antes de sair.", tab: "problems" },
  { id: "agents", ask: "Quais agentes as pessoas usam?", name: "Uso por agente", menu: "Agentes", hue: "#45c2a8", icon: MessagesSquare, explain: "Quem enviou as mensagens, quais agentes as receberam e quantas respostas deram.", tab: "usage" },
  { id: "top", ask: "O que as pessoas mais fazem?", name: "Recursos e ferramentas", hue: "#66c7e8", icon: Zap, explain: "Os recursos do app e as ferramentas do Hangar que os agentes mais chamam.", tab: "usage" },
  { id: "effort", ask: "Que modelos estão em uso?", name: "Modelo e esforço", menu: "Modelos", hue: "#a8aff3", icon: Cpu, explain: "Com que modelo e esforço as sessões abrem.", tab: "usage" },
  { id: "places", ask: "Por onde as pessoas usam?", name: "Aparelhos", hue: "#e8b45a", icon: Smartphone, explain: "Em que app as pessoas ficam e se as sessões têm terminal.", tab: "usage" },
  { id: "events", ask: "O que mais acontece no app?", name: "Outros eventos de uso", menu: "Outros eventos", hue: "#c79be0", icon: MousePointerClick, explain: "Os demais eventos que o app conta, cada um com o detalhe que mandou.", tab: "usage" },
  { id: "speed", ask: "O Hangar está rápido?", name: "Velocidade", menu: "Resumo", hue: "#5a9fe8", icon: Timer, explain: "Quanto a pessoa espera em cada momento do Hangar. \"Normalmente\" é o tempo de metade das vezes; \"9 em 10\" mostra o tempo das vezes lentas.", tab: "speed" },
  { id: "trail", ask: "Que caminho as pessoas fazem?", name: "Caminho de uso", menu: "Caminho no app", hue: "#b5d65a", icon: Route, explain: "Por onde as pessoas passam no app, passo a passo, só pelo nome de cada ação.", tab: "usage" },
  { id: "speed-new", ask: "Quanto demora abrir uma conversa nova?", name: "Abrir uma conversa nova", menu: "Conversa nova", hue: "#5a9fe8", icon: Plus, explain: "Do toque em \"Nova conversa\" até o agente estar pronto para receber a mensagem.", tab: "speed" },
  { id: "speed-reply", ask: "Quanto demora a primeira resposta?", name: "Primeira resposta do agente", menu: "Primeira resposta", hue: "#5a9fe8", icon: MessageSquare, explain: "Do envio da mensagem até a resposta começar a aparecer. A entrega é a parte do Hangar; o resto é o modelo pensando.", tab: "speed" },
  { id: "speed-agent", ask: "Quanto demora um agente abrir outra sessão?", name: "Um agente abrindo outra sessão", menu: "Agente abre sessão", hue: "#5a9fe8", icon: Bot, explain: "Do pedido da sessão por outro agente até a primeira mensagem dele chegar nela.", tab: "speed" },
  { id: "speed-app", ask: "O app, o servidor e o ditado estão rápidos?", name: "App, servidor e ditado", hue: "#5a9fe8", icon: Smartphone, explain: "Abrir o app, entrar numa conversa, ligar o Hangar e ditar.", tab: "speed" },
  { id: "speed-other", ask: "E os outros tempos?", name: "Outros tempos", hue: "#5a9fe8", icon: Timer, explain: "As demais durações medidas, em todos os sistemas.", tab: "speed" },
  { id: "machines", ask: "Quem está atualizado?", name: "Versões", hue: "#b48cf0", icon: Monitor, explain: "Versão, sistema e canal de cada máquina.", tab: "machines" },
  { id: "env", ask: "Em que computadores o Hangar roda?", name: "Computadores", hue: "#b48cf0", icon: Laptop, explain: "O que cada máquina tem: memória, processador, agentes instalados e como o Hangar roda.", tab: "machines" },
  { id: "health", ask: "O servidor está saudável?", name: "Saúde do servidor", menu: "Servidor", hue: "#7fc98a", icon: HeartPulse, explain: "O que o servidor do Hangar registrou sobre si mesmo no período.", tab: "machines" },
  { id: "settings", ask: "Como as pessoas configuram?", name: "Preferências", hue: "#e88ab8", icon: Settings2, explain: "Quantas máquinas escolheram cada opção. Cada app manda o retrato uma vez por dia.", tab: "machines" },
  { id: "connect", ask: "Quem está usando o Connect?", name: "Connect", hue: "#e0c97a", icon: KeyRound, explain: "Contas, máquinas e aparelhos do Hangar Connect, como cada pessoa entra e as entradas que falharam. Vem do serviço do Connect, fora dos dados anônimos e sem cruzar com eles.", tab: "machines" },
  { id: "raw", ask: "Quer conferir um número?", name: "Dados brutos", hue: "#a9a0a4", icon: Table2, explain: "Cada contador como chegou, para conferir um número.", tab: "machines" },
];
export const section = (id: string) => SECTIONS.find(s => s.id === id)!;
// A busca casa qualquer nome que a pessoa vê na tela.
export const sectionText = (s: (typeof SECTIONS)[number]) => [s.name, s.menu, s.ask].join(" ");
export const firstPage = (tab: TabId) => SECTIONS.find(s => s.tab === tab)!.id;
// Endereço antigo (#s-log) ou âncora de dentro de uma seção abre a página que a contém.
export const pageOfHash = (hash: string): string | null => {
  const id = hash.replace(/^#/, "");
  if (id === "failure-details") return "problems";
  return SECTIONS.find(s => "s-" + s.id === id)?.id ?? (TABS.some(t => t.id === id) ? firstPage(id as TabId) : null);
};
