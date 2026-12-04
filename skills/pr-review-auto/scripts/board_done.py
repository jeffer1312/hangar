#!/usr/bin/env -S sh -c 'exec "$(command -v hangar-python || command -v python3)" "$0" "$@"'
"""Move to the done column every GitHub Project card of the issues a merged PR closed.

The done column is the Status option named Done or Feito. Prints one line per card; any gh failure exits non-zero.
"""
import json
import subprocess
import sys

QUERY = """
query($o:String!,$r:String!,$n:Int!){repository(owner:$o,name:$r){pullRequest(number:$n){
 closingIssuesReferences(first:100){pageInfo{hasNextPage} nodes{number projectItems(first:100){pageInfo{hasNextPage} nodes{id
  project{id title field(name:"Status"){... on ProjectV2SingleSelectField{id options{id name}}}}
  fieldValueByName(name:"Status"){... on ProjectV2ItemFieldSingleSelectValue{name}}}}}}}}}
"""
MOVE = """
mutation($p:ID!,$i:ID!,$f:ID!,$v:String!){updateProjectV2ItemFieldValue(
 input:{projectId:$p,itemId:$i,fieldId:$f,value:{singleSelectOptionId:$v}}){projectV2Item{id}}}
"""
DONE = {"done", "feito"}


def gh(*args):
    out = subprocess.run(["gh", *args], capture_output=True, text=True)
    if out.returncode:
        sys.exit(f"gh {' '.join(args[:2])}: {out.stderr.strip()}")
    return out.stdout


def main():
    pr = sys.argv[1]
    repo = gh("repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner").strip()
    owner, name = repo.split("/")
    data = json.loads(gh("api", "graphql", "-f", f"query={QUERY}", "-f", f"o={owner}", "-f", f"r={name}", "-F", f"n={pr}"))
    if data.get("errors"):
        sys.exit(f"gh api graphql: {data['errors']}")
    closing = data["data"]["repository"]["pullRequest"]["closingIssuesReferences"]
    issues = closing["nodes"]
    # ponytail: uma página de 100; passou disso, falha visível em vez de paginar
    if closing["pageInfo"]["hasNextPage"] or any(i["projectItems"]["pageInfo"]["hasNextPage"] for i in issues):
        sys.exit(f"PR #{pr}: mais de 100 issues ou cartões; mova o resto à mão")
    if not issues:
        print(f"PR #{pr} não fecha issue: nenhum cartão a mover")
    for issue in issues:
        for item in issue["projectItems"]["nodes"]:
            project, status = item["project"], item["project"]["field"]
            done = next((o for o in (status or {}).get("options", []) if o["name"].lower() in DONE), None)
            where = f"#{issue['number']} em {project['title']}"
            current = (item["fieldValueByName"] or {}).get("name")
            if not done:
                print(f"{where}: quadro sem coluna Done/Feito, ficou em {current}")
            elif current == done["name"]:
                print(f"{where}: já estava em {current}")
            else:
                gh("api", "graphql", "-f", f"query={MOVE}", "-f", f"p={project['id']}", "-f", f"i={item['id']}",
                   "-f", f"f={status['id']}", "-f", f"v={done['id']}")
                print(f"{where}: {current} -> {done['name']}")


if __name__ == "__main__":
    main()
