import type { Register } from "claude-code";
import { registerAsk } from "./ask";
import { registerBtw } from "./btw";
import { registerInput } from "./input";
import { registerPerm } from "./perm";
import { registerPlan } from "./plan";
import { registerRate } from "./rate";
import { registerState } from "./state";
import { registerSuggest } from "./suggest";
import { registerUi } from "./ui";
import { registerUserMessage } from "./userMessage";
import { registerVerificar } from "./verificar";
import { registerVisual } from "./visual";

// Um módulo por plugin é regra do engine (`hooks.json` recusa um segundo em
// `modules`), então a divisão por assunto é por ARQUIVO, composta aqui. Dois
// arquivos não podem hookar o mesmo evento sem matcher, e `$` não atravessa um
// import: cada arquivo registra os SEUS eventos e fala com a ponte sozinho.
export const register: Register = (on) => {
  registerState(on);
  registerInput(on);
  registerSuggest(on);
  registerAsk(on);
  registerPerm(on);
  registerPlan(on);
  registerRate(on);
  registerUi(on);
  // Depois do `ui.ts`: o painel do `/btw` fica por dentro da cadeia que ele espelha no app.
  registerBtw(on);
  // Também depois do `ui.ts`, para a faixa e o painel do /andamento chegarem ao app.
  registerVerificar(on);
  registerUserMessage(on);
  registerVisual(on);
};
