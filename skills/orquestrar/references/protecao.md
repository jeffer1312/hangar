# Write protection (research, review, verification)

Read when planning or opening research, review, final-review, or verification sessions.

## Opening and proof

Add `--read-only` to the contract's opening command (+ authorized account/engine flags). Team roles of the `orq` group (review, final review, verification) open with `--no-link`, because the `orq` group refuses linked children:

```bash
hangar-send --new <name> <repo> --no-link --provider <provider> --model <model> --effort <effort> --read-only
```

Phase-0 planner research opens before `orq init`, as the planner's linked child (no `--no-link`):

```bash
hangar-send --new <name> <repo> --provider <provider> --model <model> --effort <effort> --read-only
```

- Protects `cwd` repo (including subfolders/worktrees); write reports outside that tree.
- Creation fails when host cannot protect → never retry without `--read-only` (resolve at planning). Another harness's native restriction substitutes only with the same write proof. After updating Hangar, restart backend before using `--read-only` (older backend returns HTTP 422).
- Before reading diffs or running scripts, check pane's real command and prove protection in-session (refused write on existing code file + accepted write in artifacts folder):

  ```python
  import errno, os, tempfile
  try:
      fd = os.open("<existing code file>", os.O_WRONLY)
  except OSError as error:
      assert error.errno in (errno.EROFS, errno.EACCES, errno.EPERM), error
  else:
      os.close(fd)
      raise RuntimeError("code still accepts writes")
  with tempfile.TemporaryFile(dir="<artifacts folder>") as artifact:
      artifact.write(b"ok")
  ```

- Record proof in first report and repeat in every new session (an old session gains no protection from new instructions; protection is never inferred from session name). Reopening/resuming from Archive preserves `--read-only` and repeats proof; live resume recreating pane is refused. Research subagents require inherited protection or verified native restriction, not prose.

## Writing tests & mutations

Run writing checks (caches/artifacts) and mutations in a disposable copy outside the protected tree, from the frozen round object (or approved tip in final review), via `orq proof -- <command>` at `$ORQ_PROOF_ROOT/sandbox`:

```bash
git clone --no-hardlinks --no-checkout -- <repo> "$ORQ_PROOF_ROOT/sandbox"
git -C "$ORQ_PROOF_ROOT/sandbox" checkout --detach <object>
```

- Verify copy's `HEAD`, prepare env per plan, mutate only the copy (never `git worktree add` from protected tree; fixes stay with executor), copy results to durable dir before exit (`orq` removes stage + caches). Confirm stage path is gone before delivering verdict (removal failure blocks round completion).

## Limits

Linux with `bwrap` only (no Windows equivalent). Blocks writes on protected paths only — does not isolate external services, Hangar API, tmux, or `/proc`; never ask another process to modify the checkout.
