#!/usr/bin/env python3
"""A descrição do PR traz a seção "## Revisão local" (CLAUDE.md, "Revisão de código: o PR nasce pronto para mesclar").

Lê a descrição na variável PR_BODY, nunca num argumento: o texto é de quem abriu o PR.
Uso: PR_BODY="$body" check-local-review.py
Saída 0 = a seção existe; 1 = falta.
"""
import os
import re
import sys
import unicodedata

# Mesmo recuo que o hook do gh pr create aceita (scripts/hook-pr-novidade.mjs).
HEADING = re.compile(r"^[ \t]*##[ \t]+Revisão local\b", re.M)

MESSAGE = (
    'A descrição do PR não tem a seção "## Revisão local". Antes de mesclar: mescle a origin/main na branch, '
    "rode a skill simplify e depois code-review high no diff, confira as regras do CLAUDE.md e de docs/decisoes/ "
    'que o diff toca e corrija o que achar. Depois edite a descrição do PR com "## Revisão local" (o commit em que '
    'a revisão rodou e o que ela achou) e, se o PR muda uma regra, "## Regras alteradas" com o motivo. '
    "Editar a descrição basta: este check roda de novo sem commit novo."
)


def main() -> int:
    if HEADING.search(unicodedata.normalize("NFC", os.environ.get("PR_BODY", ""))):
        return 0
    if os.environ.get("GITHUB_ACTIONS"):
        print(f"::error title=Falta a revisão local::{MESSAGE}")
    else:
        print(f"falta: {MESSAGE}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
