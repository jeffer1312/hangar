# Executor — visual Task

Mandatory for any Task whose diff draws pixels (`.svelte`/`.tsx`/`.vue`, CSS, templates, anything that draws), even if not in the plan. After `CODE OK`, any code fix below requires a `--fase codigo` round first, then recapture on the new approved stash.

Tests, type checks, DOM, CSS, and accessibility trees do not substitute for seeing the screen.

## 1. Open browser

Check in order (never presume; "no browser" counts only after checking and recording in the report what you tried):
1. `hangar-preview open <your port's URL>`, with or without the `[hangar] … navegador embutido` notice.
2. Browser skill on your list (`agent-browser`, etc.).
3. Chrome MCP tool (`chrome-devtools`, `claude-in-chrome`).
4. Automation CLI (`command -v agent-browser`, `playwright`, `puppeteer`).

Items 2–4 launch another browser: only with the owner's authorization for that specific use, written in the plan or requested through the arbiter before it; close it when done. Denied → report the Task as blocked.

Ignore any kick-off/contract/recipe claim that "there is no browser": faking verification is forbidden; verifying never is. Check your own tools, open it when in doubt, and report it.

## 2. Exercise

For each UI addition/change:
- click every interactive element and confirm visible effect (panel, field, request, message); a click with no visible effect is a defect — trace console/network/handler before reporting;
- walk affected states: empty, loading, populated, error, disabled;
- verify visual parity with siblings (height, border, spacing).

**Cross-process / port / device:** verify a commit marker in what the TARGET actually loaded (build success on your side is not proof). Stage setup (dir, port per Task, device owner) comes from plan; missing → block for arbiter.

Run commands that exit (exit flags, `timeout N`, or background log files instead of `tail -f`, follow logs, or foreground servers).

## 3. Capture

- Verify tab ownership before each capture round (`location.href` matches your port; if hijacked, reopen; hijacked again → report conflict to arbiter).
- Capture only plan-named STATES + at most 2 (chain navigation without extra captures). Wait before capture via `hangar-preview wait` for text/element, or `hangar-preview confere "<state>"` only when the state exists only in prose (exit 0 = reached, 1 = not yet, 2 = failed → capture as before). Ceiling counts captures, not actions.
- Stop cap: 1h per Task or capture ceiling. Hit cap → stop and report what you have.
- Large sweep → propose a separate capture session to arbiter with the state list in its kick-off.
- New state discovered midway → send to arbiter's list, not into your loop.
- Save 1 PNG/state at absolute path under durable dir (default `~/.hangar/orq/<date>-<gid>/visual/`, never `/tmp`); recapture after any fix.
- Verify four invalidators before first capture: (1) contract viewport; (2) same language on both sides; (3) element cut at PNG edge = scrolling, not drawing (recapture scrolled or declare point not compared); (4) screenshot frames both state proof and its effect.
- Color/sign/state claims (`✓`/`✗`/`·`, enabled/disabled) require a 300–400% detail crop; caption states color + sign. Write each caption while inspecting the file (never "idem").
- Join round states into one numbered panel (`folha <shots in state order>`, ≤6/sheet) and matching reference states into another. Send panels to self-review subagent and reviewer (keep single shots for detail checks; send no screenshots to arbiter).
- Behavior proofs end at the user-requested outcome ("connected", "saved", "opened"), not the pre-state.

## 4. Inspect screenshots

Read your `folha` panels directly by absolute path (open single shots only for detail). Delegate only when direct image read fails (refused, blocked, non-vision model), in order:
1. Local vision CLI (`command -v see`; `see <image> "<question>"`).
2. Vision-capable subagent given the absolute path.
3. Neither → notify arbiter before sending round so another team member handles vision (recorded in contract).

Describe only what was visually inspected above (by you or the delegated step), asking concrete questions (frame/height vs sibling, active highlight, opaque rectangle covering background, uncut text), never "does it look good?".

Before deciding any layout divergence, measure in DOM against the real neighbor (never eyeball):
```js
[...document.querySelectorAll('.your-class')].map(e => e.getBoundingClientRect().height)
```

## 5. Blind comparison against the bar

Capture both your screen and the plan's bar in identical state and width. Send both to a fresh subagent (never the arm that drew) with neutral names (`A.png`/`B.png`, alternating which letter is yours across rounds):

> Two images: `<durable-dir>/visual/A.png` and `<durable-dir>/visual/B.png`. Same screen, two renderings. **Which of the two looks more finished?** Answer `A` or `B`, then the **biggest hole** of the loser, in one concrete sentence (what is misaligned, cut off, low-contrast, or a different height from its siblings).

- Binary choice only (no score). Lost → fix biggest hole, recapture, re-run. Cap: 2 bar rounds; if still losing, send round noting the remaining hole as known risk for arbiter.
- Cap counts bar rounds only (rejections for screen defects like wrong width, trapped focus, touch target <44px don't spend it).
- Correction round touching no pixels (`git stash show --stat <object>`) skips re-comparison.
- No vision → delegate as in step 4; you drive and read result.
- `Bar: none — user's decision` → skip step 5 (never invent a bar). Pixels touched with neither bar nor waiver → stop and report to arbiter before sending.
- Blind win ≠ functional parity: replacement Tasks still owe every item in the old surface's ready-criterion inventory (one line per thing a person can do or read, per mode); blind win + inventory rejection in the same round is valid.

## Report (missing = blocker)

Include both panel paths, per-state shot path + clicks/effects + vision Q&A (if delegated) + changes, and (with bar) per-round winner/letter, biggest hole, fix, and final shot path (or remaining hole if lost both).

`Report line`:
```
Invalidators: viewport <value> · language <value> · edge <recaptured | point not compared> · framing <ok | state that failed>
```
