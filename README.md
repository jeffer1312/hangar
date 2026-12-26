<picture>
  <source media="(max-width: 600px)" srcset="assets/readme/hero-phone.webp" />
  <img src="assets/readme/hero.webp" width="100%" alt="All your coding agents in one hangar: the Hangar desktop app with sessions, code and a real terminal, and the phone app answering an agent question" />
</picture>

<h1 align="center">Hangar: desktop app for Claude Code, Codex and other coding agents</h1>

<p align="center">
  Every session in one native window, and on your phone.<br />
  The agents keep running on your machines; Hangar is the control tower.<br />
  <b>Free, open source and self-hosted.</b>
</p>

<p align="center">
  <a href="https://github.com/jeffer1312/hangar/releases/download/native-latest/Hangar-windows-x86_64.exe"><img src="assets/readme/dl-windows.webp" width="160" alt="Download Hangar for Windows" /></a>
  <a href="#install"><img src="assets/readme/dl-linux.webp" width="160" alt="Download Hangar for Linux" /></a>
  <a href="#macos"><img src="assets/readme/dl-macos.webp" width="160" alt="Install Hangar on macOS" /></a>
  <a href="https://apps.apple.com/app/id6843352272"><img src="assets/readme/dl-iphone.webp" width="160" alt="Download Hangar on the App Store" /></a>
  <a href="https://play.google.com/store/apps/details?id=br.dev.hangar"><img src="assets/readme/dl-android.webp" width="160" alt="Get Hangar on Google Play" /></a>
</p>

<p align="center">
  <a href="https://hangar.dev.br/en/"><b>hangar.dev.br</b></a>
  ·
  <a href="docs/USAGE.md">User guide</a>
  ·
  <a href="LICENSE">AGPL-3.0</a>
</p>

<picture>
  <source media="(max-width: 600px)" srcset="assets/readme/agents-phone.webp" />
  <img src="assets/readme/agents.webp" width="100%" alt="Works with Claude Code, Codex, Antigravity, Pi, omp, Kimi Code and OpenCode" />
</picture>

> Independent tool. Not affiliated with or endorsed by Anthropic, OpenAI, Google, Moonshot AI or the
> Pi and OpenCode projects. Screenshots and clips use synthetic demo data.

## Install

Download the app on the computer where your agents run and open it.

| System | Download |
| --- | --- |
| **Windows** x64 | [Hangar-windows-x86_64.exe](https://github.com/jeffer1312/hangar/releases/download/native-latest/Hangar-windows-x86_64.exe) |
| **Linux** x64 | [.deb](https://github.com/jeffer1312/hangar/releases/download/native-latest/Hangar-linux-x86_64.deb) (Ubuntu 24.04+, Debian 13+) · [.rpm](https://github.com/jeffer1312/hangar/releases/download/native-latest/Hangar-linux-x86_64.rpm) (Fedora 40+) · [.tar.gz](https://github.com/jeffer1312/hangar/releases/download/native-latest/Hangar-linux-x86_64.tar.gz) |
| **macOS** | [One command](#macos) installs the server and the app |
| **Phone** | [App Store](https://apps.apple.com/app/id6843352272) · [Google Play](https://play.google.com/store/apps/details?id=br.dev.hangar) |

**On Windows and Linux the app does the rest, no terminal needed.** It asks which agents you use and
whether you want access away from home, installs what is missing and ends by connecting your phone.
It takes about five minutes.

The app is not signed yet, so Windows SmartScreen warns the first time: *More info → Run anyway*.

You need at least one agent: Claude Code, Codex, Antigravity, Pi, omp, Kimi Code or OpenCode 2.0.18+.
If you have none, Hangar installs Claude Code.

### macOS

The app can't install the server on macOS yet. Run this in the terminal (it needs `git` and
Node 20+); it also puts Hangar in `~/Applications`:

```bash
curl -fsSL https://raw.githubusercontent.com/jeffer1312/hangar/main/bootstrap.sh | bash
```

To control a Hangar that runs on another computer, the app alone is enough:
[Apple Silicon](https://github.com/jeffer1312/hangar/releases/download/native-latest/Hangar-macos-aarch64.zip) · [Intel](https://github.com/jeffer1312/hangar/releases/download/native-latest/Hangar-macos-x86_64.zip). The first time,
right-click it → *Open*.

### Without the desktop app

For a server with no screen, or if you prefer the terminal. Linux uses the same command as macOS; on
Windows, run this in PowerShell:

```powershell
irm https://raw.githubusercontent.com/jeffer1312/hangar/main/bootstrap.ps1 | iex
```

Something didn't start? `hangar-doctor` says what is missing and how to fix it. Installer options,
the test channel and installing from a git checkout are in the [user guide](docs/USAGE.md).

## Why

One agent session is easy. Hangar is for when there are ten: some working, some waiting on a
question, some on another machine, one of them on your phone while you're out for lunch.

- **Your terminal stays your terminal.** Hangar doesn't reimplement any agent. Each session is the
  original CLI, with your skills, hooks and accounts. Run `claude`, `codex`, `pi`, `omp`, `kimi` or
  `agy` in a terminal and it shows up in the app.
- **Or no terminal at all.** Claude, Codex, Antigravity and OpenCode can run without one: permissions
  and questions arrive as cards, and restarting Hangar doesn't cut the turn.
- **Your code stays on your machines.** So do conversations and logins. Each agent still talks to its
  own provider, and Hangar sends [anonymous usage and error data](docs/telemetria.md) that you can turn off.

## What you get

### Many agents, one list

Claude writes the webhook while Pi translates, Kimi runs the tests and Codex calls you from the sidebar.
Sessions that need you float to the top.

<a href="site/media/agents.mp4"><img src="assets/readme/f-agents.webp" width="100%" alt="Sessions in the sidebar, one of them waiting for an answer, next to a conversation with code and a table" /></a>

### Sessions that talk

One agent messages another, agrees on a shared contract and reports when it's done. Pair two sessions or
build a working group.

<a href="site/media/pair.mp4"><img src="assets/readme/f-group.webp" width="100%" alt="A review session receiving a message from its pair and asking before applying the fix" /></a>

### Orchestration with review

Planner, executor and an independent reviewer, each in its own session, even on different models. A gate
between tasks and a final branch review before push.

<a href="site/media/orq.mp4"><img src="assets/readme/f-orq.webp" width="100%" alt="Orchestration panel with tasks, team and a decision waiting for you" /></a>

### What each agent spent

Tokens and estimated cost by day, provider, source and project. An estimate, not an invoice.

<a href="site/media/costs-chart.jpg"><img src="assets/readme/f-costs.webp" width="100%" alt="Daily token usage chart, cost by type and cache savings" /></a>

### And also

- **A real terminal, built in**, under the conversation.
- **A browser per session** (Windows and Linux). The agent opens the page it just changed, clicks,
  fills the form and takes the screenshot while you watch.
- **Git without leaving the chat.** Pick files with checkboxes, discard per file, commit, push, pull
  and browse history. Start a session in a fresh worktree.
- **Across machines.** Your desktop, laptop and server in one list, and agents on one machine can
  message or open sessions on another.
- **Pass the baton.** Out of quota mid-task? One button opens a new session on another account, model
  or CLI, already knowing what the current one was doing.
- **Your tools, with permission.** Agents can use Gmail, Drive, Calendar and other services, read
  WhatsApp chats and draft replies that only go out when you approve.
- **Computer Use.** Agents operate desktop programs on Windows and Linux.
- **Scheduled tasks and night mode.** Run prompts at a set time, or let sessions work until morning and
  read the report.
- **Password vault.** Agents use a password or token without the value going through the chat.
- **Search every conversation**, live and closed, and resume an old one on the right account.
- **Speak and listen.** Dictation that keeps file names intact, answers read aloud and a live voice
  assistant (needs a Codex account).
- **Other models in Claude Code.** Run a Claude session on another provider and keep skills, hooks and
  history.
- **Agents drive it too.** Through the `hangar` MCP server, an agent creates sessions, messages the
  others and drives its browser.

The interface is in English and Portuguese.

### On your phone

<img src="assets/readme/phones.webp" width="100%" alt="The phone app answering an agent question and showing the finished fix, with the same session open on the desktop" />

Left your desk? The session comes along. Answer the question that blocked the agent, approve a
permission, interrupt, or queue and dictate the next prompt. It works on your Wi-Fi and, away from
home, through Hangar Connect (an account and password) or Tailscale.

## How it works

```text
   Desktop app (Rust)          Phone app (Expo)
           │                          │
           └── HTTPS / SSE / WebSocket ┘
                         │
             hangar-server (Rust, :8765)
        runs on the computer where the agents are
                         │
   Claude Code · Codex · Antigravity · Pi · omp · Kimi Code · OpenCode
```

Chat content comes from each agent's structured transcript, never from scraping the terminal. Sessions
with a terminal run in tmux (psmux on Windows), which is used only for live state and input; the others
run as managed processes.

Repository map: `crates/` (Rust server), `desktop-native/` (Rust desktop app), `mobile/` (Expo phone
app), `packages/core` (shared TypeScript), `site/` (hangar.dev.br), `skills/` (agent skills shipped with
Hangar). Some server routes are described in [`docs/server-api.md`](docs/server-api.md) (Portuguese).

## Security model

Treat Hangar like a remote shell: whoever holds the token drives your agents with your user's
permissions.

- After the install, your whole local network can reach the server and the token is the only lock. Use
  it on networks you trust.
- Never expose the main port (8765) through a router port-forward or a public tunnel. Away from home,
  use Hangar Connect or Tailscale.
- Hangar Connect is optional. It relays encrypted traffic through the project's server, which doesn't
  read it, and each new device has to be approved. A compromised relay is outside that guarantee.
- Sharing a session creates a one-time link that opens in the other person's Hangar app. Over the
  internet it needs Tailscale, which publishes a separate guest port (8766) that refuses your token.
  Share only with people you trust: that session can run commands on your machine.
- Keep tokens, cookies and provider keys out of screenshots and issues.

## Development

```bash
# Server on loopback
scripts/cargo-pinned build -p hangar-server
CP_RUST_SERVER_BIN="$PWD/crates/target/debug/hangar-server" \
  CP_AUTH_TOKEN="$(openssl rand -hex 24)" CP_LAN_BIND_IP=127.0.0.1 ./scripts/hangar-server-command

# Desktop app
cargo run --manifest-path desktop-native/Cargo.toml

# Phone app: see mobile/README.md

# Checks
scripts/cargo-pinned check -p <crate>
npm run check                      # types of packages/core and the phone app
```

Contributor notes, architecture rules and the decisions behind them are in
[`AGENTS.md`](AGENTS.md) and [`docs/decisoes/`](docs/decisoes/).

<img src="assets/readme/closing.webp" width="100%" alt="The seven agents parked inside a lit hangar at night" />

## Sponsor

Hangar is sponsored by [Promedico](https://pmedico.com).

## License

Copyright (c) 2026 Jefferson Felizardo.

Hangar is licensed under the [GNU Affero General Public License v3.0](LICENSE) (`AGPL-3.0-only`).
Contributions are welcome under the terms in [`CONTRIBUTING.md`](CONTRIBUTING.md).

The **Hangar** name and the brand assets in [`assets/brand/`](assets/brand/) are not covered by
the code license and may not be used to brand or promote forks or third-party distributions.
