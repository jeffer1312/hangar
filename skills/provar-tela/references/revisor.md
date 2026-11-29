# Reviewer — visual gate

Applies only when diff draws pixels (otherwise follow normal flow).

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir from kick-off>`.

## Proof of seeing (missing = BLOCKER)

- Round must include absolute per-state screenshot paths, concrete visual questions, and answers (DOM/CSS/a11y trees don't substitute; pre-fix screenshots don't count).
- With bar: `Proof:` points to visual report listing per round who won, which letter was executor's, biggest hole, and fix ("compared and looks good" blocks).

## Bar audit (one pass, no redo)

Do not redo executor's blind protocol. Make one final pass over final screenshot vs bar checking:
- swapped bar / failed invalidators (viewport, language, edge-cut, effect framed with state);
- winner still broken (opaque box over wallpaper, clipped text, uncaptured state).

## Bar vs screen defect

- **Bar** (mock fidelity): at round cap the bar closes and nobody redoes it (remaining aesthetic gap is `NOTED`; losing both rounds is not an automatic blocker — judge the remaining hole).
- **Screen defect** (broken UI: overlap, illegible text, missing notice, small touch target, wrong width, trapped/lost modal focus): no cap, blocks until fixed, doesn't spend bar cap.
- Correction round touching no pixels (`git stash show --stat <object>`) skips re-comparison.

## Missing or waived bar

- Pixels touched with no bar and no waiver in contract → `DEVOLVIDO` (adds to unjudgeable list): `"Task N draws a screen and the contract carries neither a bar nor a waiver; the bar is the user's decision"`. Never propose one, pick one, or judge as if it existed.
- `Bar: none — user's decision` → judge per-state screenshots normally (missing state = finding) without enforcing a bar.

## Efficient inspection

- Read only the round's two final panels (yours and the reference's) at the end and verify each state matches its caption; open single shots only for unsettled details (color, sign, enabled) and check color/symbol claims on the zoomed crop.
- Catch: shot not proving caption, wrong-moment shot (pre-fix, mid-transition), missing state.
- Capturer's text is input; judgment is yours. Visual Task without vision → `orq notify "[decisao] T<N>: visual Task, I cannot see images"`.

## Report line

```
Screens: <2 panels + N single shots for detail> · invalidators: <ok | which failed> · bar: <result | "waived by <who>">
```
