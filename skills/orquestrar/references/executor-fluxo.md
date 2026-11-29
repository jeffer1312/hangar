# Executor — the flow Task

Applies to Tasks creating or changing orchestration (tmux, CLI, process, account, network).

## Run the flow

- Run end to end against the real source (real tmux, CLI, test account) before sending and paste observed result in report.
- Suite count dropping below base is a mandatory report note.
- Doubles replace I/O only, never the function under test.
- Tasks changing destination, credential, or target deliver a test with real libraries + internal control (neighboring working path measured in the same test).
- Two-ended flow proof checks both ends' contents (files/IDs), never a UI-painted status.
- Evidence must distinguish paths (e.g., "went to right server" states which server was active at that instant).

## Report line

```
Flow: <command run end to end against the real source> → <what happened, pasted> · suite count <base → now>
```
