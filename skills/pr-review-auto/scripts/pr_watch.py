#!/usr/bin/env -S sh -c 'exec "$(command -v hangar-python || command -v python3)" "$0" "$@"'
"""Watch a GitHub PR and print one JSON line per event worth waking the agent for.

Run under the Monitor tool: stdout is the event stream. State lives in
~/.cache/hangar-pr-watch/ so re-arming after the 30 min Monitor cap does not re-emit.
"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

QUERY = """
query($o:String!,$r:String!,$n:Int!){viewer{login}
 repository(owner:$o,name:$r){viewerPermission pullRequest(number:$n){
  state isDraft mergeable mergeStateStatus headRefOid url
  reviewThreads(first:100){totalCount nodes{id isResolved isOutdated path line
   root:comments(first:1){nodes{databaseId}}
   comments(last:1){nodes{databaseId author{login} url body}}}}
  reviews(last:30){nodes{databaseId author{login} state commit{oid} body url}}
  comments(last:30){nodes{databaseId author{login} url body}}
  commits(last:1){nodes{commit{author{user{login}} statusCheckRollup{contexts(first:100){totalCount nodes{__typename
   ... on CheckRun{name status conclusion title} ... on StatusContext{context state}}}}}}}}}}
"""
BOT = "coderabbitai"
OK = {"SUCCESS", "SKIPPED", "NEUTRAL"}
PENDING = {"PENDING", "EXPECTED", "QUEUED", "IN_PROGRESS", "WAITING", "REQUESTED"}
# Titles of CodeRabbit's check on its two permanent skips: every file filtered out, or more files than its limit.
# The check, not the comment: CodeRabbit rewrites the comment minutes later without the reason.
UNREVIEWABLE = ("no files to review", "exceed the limit")
# They only show up once the jobs before them end: without them, an empty `pending` may be the gap between two jobs.
GATES = {"merge-gate", "ci-gate"}
MISSING_WAIT = 600
LINE_MAX = 450  # Monitor cuts each line near 500 characters
QUERY_FAILURES = 7  # about 2 min at the default interval
TAKEOVER = re.compile(r"^pr-review-auto: assumido por \S+", re.M)

# Windows pipes default to the ANSI codepage, which cannot encode emoji in bot comments.
sys.stdout.reconfigure(encoding="utf-8")
sys.stderr.reconfigure(encoding="utf-8")


class Fatal(Exception):
    """Retrying will not help: stop the watch and say why."""


def emit(obj):
    print(json.dumps(obj, ensure_ascii=False), flush=True)


def preview(text, n=240):
    text = re.sub(r"<!--.*?-->", "", text or "", flags=re.S)
    return " ".join(text.split())[:n]


def fetch(owner, repo, number):
    out = subprocess.run(
        ["gh", "api", "graphql", "-f", f"query={QUERY}", "-F", f"o={owner}", "-F", f"r={repo}", "-F", f"n={number}"],
        capture_output=True, text=True, encoding="utf-8", timeout=60,
    )
    data = json.loads(out.stdout or "{}", strict=False)
    if any(e.get("type") == "NOT_FOUND" for e in data.get("errors") or []):
        raise Fatal(f"PR {number} not found in {owner}/{repo}")
    if out.returncode != 0:
        raise RuntimeError(out.stderr.strip()[:300])
    if data.get("errors"):
        raise RuntimeError(str(data["errors"])[:300])
    repository = data["data"].get("repository") or {}
    pr = repository.get("pullRequest")
    if pr is None:
        raise Fatal(f"PR {number} not found in {owner}/{repo}")
    pr["viewerPermission"] = repository.get("viewerPermission")
    return data["data"]["viewer"]["login"], pr


def snapshot(me, pr):
    head = pr["headRefOid"]
    if pr["reviewThreads"]["totalCount"] > 100:
        raise Fatal("more than 100 review threads; the watcher only reads the first page")
    threads, bot_tails = [], {}
    for t in pr["reviewThreads"]["nodes"]:
        last = (t["comments"]["nodes"] or [{}])[-1]
        item = {
            "id": t["id"], "root_comment_id": (t["root"]["nodes"] or [{}])[0].get("databaseId"),
            "path": t["path"], "line": t["line"], "outdated": t["isOutdated"], "resolved": t["isResolved"],
            "last_by": (last.get("author") or {}).get("login"), "last_id": last.get("databaseId"),
            "url": last.get("url"), "text": preview(last.get("body")),
        }
        if item["last_by"] == BOT:
            bot_tails[t["id"]] = item
        if not t["isResolved"]:
            threads.append(item)
    reviews = [
        {"id": r["databaseId"], "url": r["url"], "nitpicks": "Nitpick comments" in (r["body"] or ""),
         "text": preview(r["body"])}
        for r in pr["reviews"]["nodes"]
        if (r["author"] or {}).get("login") == BOT and (r["commit"] or {}).get("oid") == head
    ]
    bot_comments = [
        {"id": c["databaseId"], "url": c["url"], "text": preview(c["body"])}
        for c in pr["comments"]["nodes"] if (c["author"] or {}).get("login") == BOT
    ]
    # Only the newest takeover line counts: whoever posted it last is the one watching.
    takeovers = [(c["author"] or {}).get("login") for c in pr["comments"]["nodes"] if TAKEOVER.search(c["body"] or "")]
    taken_over_by = takeovers[-1] if takeovers and takeovers[-1] != me else None
    checks, coderabbit, unreviewable = [], None, False
    commit = (pr["commits"]["nodes"] or [{}])[0].get("commit", {})
    rollup = commit.get("statusCheckRollup") or {}
    contexts = rollup.get("contexts") or {}
    if contexts.get("totalCount", 0) > 100:
        raise Fatal("more than 100 checks; the watcher only reads the first page")
    # A list, not a dict: jobs with the same name must not hide each other's failure.
    for c in contexts.get("nodes", []):
        if c["__typename"] == "StatusContext":
            name, st = c["context"], c["state"]
        else:
            name, st = c["name"], (c["conclusion"] or c["status"])
        if name == "CodeRabbit":
            coderabbit = st
            unreviewable = any(reason in (c.get("title") or "").lower() for reason in UNREVIEWABLE)
        else:
            checks.append((name, st))
    return {
        "head": head, "state": pr["state"], "draft": pr["isDraft"], "mergeable": pr["mergeable"],
        "blocked": pr["mergeStateStatus"] == "BLOCKED", "coderabbit": coderabbit, "threads": threads, "me": me,
        "taken_over_by": taken_over_by,
        "viewer_permission": pr.get("viewerPermission"),
        "reviews_on_head": reviews, "bot_comments": bot_comments[-3:],
        "unreviewable": unreviewable,
        "failed": sorted({n for n, s in checks if s not in OK and s not in PENDING}),
        "pending": sorted({n for n, s in checks if s in PENDING}),
        "gates_missing": sorted(GATES - {n for n, s in checks if s == "SUCCESS"}), "url": pr["url"],
        "_bot_tails": bot_tails, "_head_by": ((commit.get("author") or {}).get("user") or {}).get("login"),
    }


def wake_signature(s):
    """What changes here deserves a wake-up; pending CI progress and the agent's own notes do not."""
    key = {
        "head": s["head"], "coderabbit": s["coderabbit"], "failed": s["failed"],
        "mergeable": s["mergeable"] == "CONFLICTING", "draft": s["draft"],
        "threads": sorted((t["id"], t["last_id"]) for t in s["threads"] if t["last_by"] != s["me"]),
        "reviews": sorted(r["id"] for r in s["reviews_on_head"]),
        "bot_comments": [c["id"] for c in s["bot_comments"]],
    }
    return hashlib.sha1(json.dumps(key, sort_keys=True).encode()).hexdigest()


def seen_of(s):
    return {"head": s["head"], "coderabbit": s["coderabbit"], "draft": s["draft"],
            "reviews_on_head": [r["id"] for r in s["reviews_on_head"]],
            "bot_comments": [c["id"] for c in s["bot_comments"]]}


def actionable(s, seen, reopened):
    """False only when the agent has nothing to do about the change; a wrong False hides an event, so in doubt True."""
    new_head = s["head"] != seen.get("head")
    return bool(
        reopened or s["failed"] or s["mergeable"] == "CONFLICTING" or s["draft"] != seen.get("draft", False)
        or s["threads"]  # the agent's own too: left open, it blocks `ready`
        or any(i["id"] not in seen.get(k, []) for k in ("reviews_on_head", "bot_comments") for i in s[k])
        or (new_head and s["_head_by"] != s["me"])
        or (s["coderabbit"] not in (None, *PENDING) and (new_head or s["coderabbit"] != seen.get("coderabbit"))))


def change_event(pr, s, reopened):
    """What decides comes first and the line fits in LINE_MAX; the detail stays in --once."""
    event = {
        "event": "change", "pr": pr, "failed": [n[:80] for n in s["failed"]], "mergeable": s["mergeable"],
        "coderabbit": s["coderabbit"], "open_threads": len(s["threads"]),
        "threads": [t["root_comment_id"] for t in s["threads"] if t["last_by"] != s["me"]],
        "replies_in_resolved_threads": [t["last_id"] for t in reopened],
        "reviews_on_head": [r["id"] for r in s["reviews_on_head"]],
        "bot_comments": [c["id"] for c in s["bot_comments"]], "draft": s["draft"], "head": s["head"][:12],
    }
    # `failed` last: on a tie, max() takes the first, so the ids are cut before it.
    lists = [v for v in event.values() if isinstance(v, list)][::-1]
    while len(json.dumps(event, ensure_ascii=False)) > LINE_MAX and any(lists):
        max(lists, key=len).pop()
        event["truncated"] = True
    return event


def ready_signature(s):
    """The state one `ready` stands for: any change here announces it again."""
    return wake_signature(s) + json.dumps(
        [s["pending"], s["mergeable"], len(s["threads"]), s["viewer_permission"], s["blocked"]])


def held_ready_file(owner, repo, pr):
    return Path.home() / ".cache" / "hangar-pr-watch" / f"{owner}_{repo}_{pr}.held-ready"


def local_review_file(owner, repo, pr):
    return Path.home() / ".cache" / "hangar-pr-watch" / f"{owner}_{repo}_{pr}.local-review"


def locally_reviewed_head(owner, repo, pr):
    try:
        text = local_review_file(owner, repo, pr).read_text().strip()
    except OSError:
        return None
    try:
        mark = json.loads(text)
    except ValueError:  # plain head written by an earlier version
        return text
    return mark.get("head") if isinstance(mark, dict) else None


def ready(s, reviewed_head):
    # NEUTRAL (rate limit) and SKIPPED by path filter or PR size: CodeRabbit concluded without reviewing this head;
    # only a local review replaces it. Any other skip (a draft, say) still waits for CodeRabbit.
    sem_revisao = s["coderabbit"] == "NEUTRAL" or (s["coderabbit"] == "SKIPPED" and s["unreviewable"])
    reviewed = s["coderabbit"] == "SUCCESS" or (sem_revisao and reviewed_head == s["head"])
    return (s["state"] == "OPEN" and not s["draft"] and not s["taken_over_by"] and s["mergeable"] == "MERGEABLE"
            and reviewed and not s["threads"] and not s["failed"] and not s["pending"] and not s["gates_missing"])


def missing_checks(s, reviewed_head):
    """Checks that never showed up on a head with everything else ready: nothing else would ever wake the agent."""
    absent = s["gates_missing"] + (["CodeRabbit"] if s["coderabbit"] is None else [])
    rest = {**s, "gates_missing": [], "coderabbit": s["coderabbit"] or "SUCCESS"}
    return absent if absent and ready(rest, reviewed_head) else []


def load_state(path):
    try:
        data = json.loads(path.read_text())
        return data if isinstance(data, dict) else {}
    except FileNotFoundError:
        return {}
    except ValueError:
        emit({"event": "state_reset", "reason": f"unreadable {path}; replaying the current snapshot"})
        return {}


def save_state(path, st):
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_text(json.dumps(st))
    os.replace(tmp, path)


def watch(a, owner, repo):
    state_file = Path.home() / ".cache" / "hangar-pr-watch" / f"{owner}_{repo}_{a.pr}.json"
    state_file.parent.mkdir(parents=True, exist_ok=True)
    st = {} if a.reset else load_state(state_file)
    st.setdefault("started", time.time())
    save_state(state_file, st)

    window_end = time.time() + a.window
    failures, missing_since, ready_sent = 0, None, None
    held_file = held_ready_file(owner, repo, a.pr)
    if a.reset:
        held_file.unlink(missing_ok=True)
    while True:
        now = time.time()
        if now - st["started"] > a.duration:
            state_file.unlink(missing_ok=True)
            emit({"control": "expired", "pr": a.pr})
            return
        if now > window_end:
            emit({"control": "window_ended", "pr": a.pr})
            return
        try:
            me, pr = fetch(owner, repo, a.pr)
            s = snapshot(me, pr)
        except Fatal:
            raise
        except Exception as e:  # network, auth, rate limit: retry silently, warn once
            failures += 1
            if failures == QUERY_FAILURES:
                emit({"event": "query_failed", "pr": a.pr, "error": str(e)})
            time.sleep(a.interval)
            continue
        if failures >= QUERY_FAILURES:
            emit({"event": "query_recovered", "pr": a.pr})
        failures = 0

        if s["state"] != "OPEN":
            state_file.unlink(missing_ok=True)
            emit({"event": "closed", "pr": a.pr, "state": s["state"], "url": s["url"]})
            return
        if s["taken_over_by"]:
            state_file.unlink(missing_ok=True)
            emit({"event": "taken_over", "pr": a.pr, "by": s["taken_over_by"], "url": s["url"]})
            return

        # A bot reply in a thread already resolved never shows up in `threads`: track its last note.
        tails = {tid: t["last_id"] for tid, t in s["_bot_tails"].items()}
        seen = st.get("bot_tails")
        reopened = [] if seen is None else [
            t for tid, t in s["_bot_tails"].items() if t["resolved"] and seen.get(tid) != t["last_id"]]

        sig = wake_signature(s)
        if sig != st.get("sig") or reopened:
            wake = actionable(s, st.get("seen") or {}, reopened)
            st.update(sig=sig, sig_since=now, bot_tails=tails, seen=seen_of(s))
            save_state(state_file, st)
            if wake:
                emit(change_event(a.pr, s, reopened))
        elif seen is None or st.get("sig_since", now + 1) > now:  # state of an earlier version, or the clock went back
            st.update(sig_since=now, bot_tails=tails)
            save_state(state_file, st)

        full = ready_signature(s)
        reviewed_head = locally_reviewed_head(owner, repo, a.pr)
        # Counted from the last wake-worthy change, not from the last green check: CI time already proves the quiet.
        if not ready(s, reviewed_head):
            # A late check or a moving base undid it, and the agent may have seen that in --once: announce the return.
            ready_sent = None
        elif now - st["sig_since"] >= a.stable and full not in (ready_sent, load_state(held_file).get("signature")):
            # Not kept on disk: a re-armed watch announces it again unless the agent held it (--hold-ready).
            ready_sent = full
            emit({"event": "ready", "pr": a.pr, "head": s["head"], "url": s["url"]})

        missing = missing_checks(s, reviewed_head)
        missing_since = (missing_since or now) if missing else None
        if missing and now - missing_since >= MISSING_WAIT and st.get("missing_warned") != s["head"]:
            st["missing_warned"] = s["head"]
            save_state(state_file, st)
            emit({"event": "checks_missing", "pr": a.pr, "missing": missing, "head": s["head"], "url": s["url"]})
        time.sleep(a.interval)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("pr", type=int)
    ap.add_argument("--repo", help="owner/name; default: the GitHub repo of the current directory")
    ap.add_argument("--interval", type=int, default=20)
    ap.add_argument("--stable", type=int, default=90)
    ap.add_argument("--window", type=int, default=29 * 60)
    ap.add_argument("--duration", type=int, default=24 * 3600)
    ap.add_argument("--reset", action="store_true", help="forget the saved state and replay what is actionable now")
    ap.add_argument("--once", action="store_true", help="print the current snapshot and exit")
    ap.add_argument("--mark-local-review", metavar="HEAD", help="record that a local review covered this head and exit")
    ap.add_argument("--hold-ready", action="store_true",
                    help="the PR stays unmerged for now: do not announce this same ready state again, and exit")
    a = ap.parse_args()
    if not a.repo:
        out = subprocess.run(["gh", "repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner"],
                             capture_output=True, text=True, encoding="utf-8", timeout=60)
        if out.returncode != 0:
            raise Fatal(f"no --repo and the current directory has no GitHub repo: {out.stderr.strip()[:200]}")
        a.repo = out.stdout.strip()
    owner, _, repo = a.repo.partition("/")
    if not owner or not repo:
        raise Fatal(f"--repo must be owner/name, got {a.repo!r}")

    if a.mark_local_review is not None:
        marker = local_review_file(owner, repo, a.pr)
        marker.parent.mkdir(parents=True, exist_ok=True)
        save_state(marker, {"head": a.mark_local_review})
        return
    if a.hold_ready:
        marker = held_ready_file(owner, repo, a.pr)
        marker.parent.mkdir(parents=True, exist_ok=True)
        save_state(marker, {"signature": ready_signature(snapshot(*fetch(owner, repo, a.pr)))})
        return
    if a.once:
        s = snapshot(*fetch(owner, repo, a.pr))
        s["local_review"] = locally_reviewed_head(owner, repo, a.pr)
        s["ready"] = ready(s, s["local_review"])
        emit({k: v for k, v in s.items() if not k.startswith("_")})
        return
    watch(a, owner, repo)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(0)
    except Exception as e:  # any death must reach the agent as an event, not only stderr
        emit({"control": "crashed", "error": f"{type(e).__name__}: {e}"})
        sys.exit(1)
