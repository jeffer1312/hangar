# The bar

- One line per pixel-touching Task (skip Tasks that draw nothing). Three mandatory tests: **named** (specific screen), **findable** (absolute screenshot path or openable app screen), **comparable** (same state and width).
- Propose 2–3 candidates already passing the three tests (1 sentence each on why it is hard) plus "no bar" instead of asking open-ended:

```
Task 3 touches Settings. Bar — pick one:
a) `EnginesSheet.svelte`, desktop modal, 1440px — same `wide`/`centered` pair.
b) `Git.svelte`, same width — same glass material, with tabs.
c) Screenshot from another product (path).
d) No bar for this Task.
```

- Weak candidates → state why and propose alternatives.
- "No bar" → write `Bar: none — user's decision, <date>` (uses `executor.md` without blind comparison).
