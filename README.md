<div align="center">

<img src="assets/logo.png" width="112" alt="aq logo">

# aq

**One ledger for everything parallel AI agent sessions share on a Mac.**

Builds, simulators, phones, browsers and test accounts are handed out from the same books.<br>
How much a command needs comes from what it used before, so you don't have to work out limits.

[![Release](https://img.shields.io/github/v/release/xiatiandeairen/agent-quay?color=2b7bb9)](https://github.com/xiatiandeairen/agent-quay/releases)
[![License](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue)](#license)
[![Platform](https://img.shields.io/badge/platform-macOS-lightgrey?logo=apple)](#requirements)
[![Rust](https://img.shields.io/badge/rust-1.89%2B-orange?logo=rust)](Cargo.toml)
[![Homebrew](https://img.shields.io/badge/brew-xiatiandeairen%2Ftap%2Faq-fbb040?logo=homebrew)](#install)
[![Claude Code plugin](https://img.shields.io/badge/Claude%20Code-plugin-d97757)](#claude-code-plugin)

English · [简体中文](README.zh-CN.md)

[Quick start](#quick-start) · [Usage](#usage) · [How it works](#how-it-works) · [FAQ](#faq)

</div>

<br>

```console
$ aq run --wait 0 -- ./build.sh                     # agent A
$ aq run --wait 0 -- ./test.sh                      # agent B
$ aq hold ios-sim --account alice --wait 0          # agent C
$ aq status --human
tasks      running 2   queued 0
resources  CPU 100%   mem 100%   disk 91%   phones 0%   simulators 0
ex_01mb0zp7hm…  running     ./build.sh
    booked heavy false mem 1458MB  timeout 1800s  estimate from measurements
ex_01mb0zp7wf…  running     ./test.sh
    booked heavy false mem 1455MB  timeout 1800s  estimate from measurements
hd_01mb0zp7zh…  waiting   devices   accounts alice

$ aq status hd_01mb0zp7zh… --wait 90                # agent C keeps waiting
{"id":"hd_01mb0zp7zh…","status":"held","devices":[{"type":"ios-sim","id":"45302788-…"}],"accounts":["alice"],"expires_in_s":3599}
```

<sub>Real output from aq 0.8.0; ids, paths and a few lines are cut. The budget was set to 4 GB for the demo, and `build.sh` and `test.sh` only hold memory. The simulator and the account were lent once memory was free again.</sub>

## Contents

- [Why aq](#why-aq)
- [Features](#features)
- [Quick start](#quick-start)
- [Install](#install)
- [Usage](#usage)
- [Configuration](#configuration)
- [How it works](#how-it-works)
- [What aq runs](#what-aq-runs)
- [Privacy](#privacy)
- [FAQ](#faq)
- [Contributing](#contributing)
- [License](#license)

## Why aq

When several agent sessions (Claude Code, Codex, …) work on the same machine, each one decides on its own to build, test or boot a simulator. None of them sees what the others are using, so they pile up, the Mac thrashes, and simulators and test accounts get overwritten by each other. `aq` is a single command the agents call instead, and it keeps one set of books for all of them:

| Problem | What aq does |
| --- | --- |
| Builds and simulators eat the same memory, and nobody adds it up | Books both against one memory budget: a simulator waits while builds fill it, and the other way round |
| Several builds at once swap the machine to death | Admits heavy tasks by free memory and disk, at most 2 at a time by default; holds everything that needs memory while macOS reports memory pressure, except commands that have always been small and quick; a new command is booked from the history of similar commands |
| Agents fight over the same simulator, device or test account | Lends each one to a single session; simulators are fresh copies, deleted on return, booted one at a time, at most one per 8 GB of RAM by default |
| Agents poll in loops waiting for results | One command waits and returns a structured status |

aq is opt-in: it schedules only what agents submit through it and never blocks other commands. It does not manage Docker containers, long-running servers, git branches or working copies.

The first run of a command starts right away, because aq has no numbers for it yet. If several agents start new, heavy commands at the same moment, those first runs can overlap; later runs are booked by what was measured.

## Features

- **No limits to work out.** Each command's CPU and memory needs are measured from its past runs in the same repository.
- **Fresh devices per borrow.** iOS simulators and Android emulators are created for each hold and deleted on return; browser sessions too.
- **Your phone stays yours.** Real devices are lent only if you list them in the config.
- **Self-cleaning.** Devices whose borrower is gone or idle are reclaimed; a crashed runner never leaves a half-started command behind.
- **Built for agents.** One JSON line per object, a ready-to-run `next` command while waiting, and exit codes grouped by what the caller should do next.
- **No daemon.** Every `aq` process works on one SQLite ledger; there is nothing to keep running.
- **Live dashboard.** `aq status --top` shows CPU, memory, disk, heavy slots, tasks and holds, like `htop`.

## Quick start

```bash
# 1. Install the aq command
brew install xiatiandeairen/tap/aq
```

```text
# 2. In Claude Code, add the plugin so every session knows when to call aq
/plugin marketplace add xiatiandeairen/agent-quay
/plugin install agent-quay@agent-quay
```

That's it: agents now run `aq run -- <build or test>` and `aq hold ios-sim` instead of calling `xcodebuild` or `simctl` directly. To watch them, run `aq status --top` in a spare terminal. Don't expect a queue on the first builds: aq measures them first.

For other agents, point them at [`skills/agent-quay/SKILL.md`](skills/agent-quay/SKILL.md), for example by referencing it from your `AGENTS.md`.

## Install

### Requirements

- macOS (tested on Apple Silicon)
- Xcode for `ios-sim`; Android SDK emulator and cmdline-tools (`avdmanager`) for `android-emu` (optional)
- `agent-browser` / `agent-desktop` only if you lend `browser` / `desktop` sessions

### Homebrew

```bash
brew install xiatiandeairen/tap/aq
```

### From source

Rust 1.89 or later:

```bash
cargo install --git https://github.com/xiatiandeairen/agent-quay --locked
```

### Claude Code plugin

The plugin gives every session the `agent-quay` skill, so agents know when and how to use it, and tells the agent how to install `aq` if it is missing.

```text
/plugin marketplace add xiatiandeairen/agent-quay
/plugin install agent-quay@agent-quay
```

What the plugin contains:

- The `agent-quay` skill (`skills/agent-quay/SKILL.md`): instructions that tell the agent when and how to call `aq`. It runs nothing by itself.
- A SessionStart hook (`hooks/session-start.sh`): checks whether `aq` is on `PATH`. If it is missing, it adds one line to the session context asking the agent to tell the user to run `brew install xiatiandeairen/tap/aq`. It does not install anything, change any setting or use the network.

The plugin does not ship the `aq` binary or any MCP server. Install `aq` separately as shown above.

## Usage

```bash
aq run -- xcodebuild -scheme App -destination 'generic/platform=iOS Simulator' build
aq status <id> --wait 60            # keep waiting on a queued or running task
aq hold ios-sim --account alice     # borrow a fresh simulator plus a test account
aq release <hold-id>                # give them back
aq cancel <id>                      # drop a queued or running task
aq first <id>                       # you decide what goes next: move it to the front (--undo to step back)
aq status --human                   # everything on this machine, readable
aq status --top                     # live dashboard, like htop (Ctrl-C to quit)
aq status --top --json              # the same dashboard once, as one JSON object, for other programs
```

Device types for `hold`: `ios-sim`, `android-emu`, `ios-device`, `android-device`, `browser`, `desktop`. Repeat a type to borrow several; the whole set is lent at once or queued as one. Simulators can pin a system version and model: `ios-sim@26.2`, `"ios-sim@26.2:iPhone 16 Pro"`, `android-emu@35:pixel_7`. With `slim_sims = true`, iOS simulators come with about 100 background services switched off (marked `slim: true`); `ios-sim+stock` asks for a full one. With `clone_sims = true`, they are copied from a seed (marked `cloned: true`); `ios-sim+fresh` asks for one created from scratch. If copies turn out to share data, the results of `aq run` commands that name the simulator and of `aq release` carry `data_shared: true`: do not trust what ran on it. If this Mac cannot make that combination (runtime or system image not installed, model not supported), the hold is rejected at once with what is installed and how to install the missing one; aq never installs anything itself.

### Output

Each command prints one JSON line per object; act on its `status` (`queued`, `running`, `ok`, `failed`, `held`, `rejected`, …). An agent submitting a build, then another submitting the tests (ids and paths shortened):

```console
$ aq run --wait 0 -- ./build.sh
{"id":"ex_01m7znrb5p…","status":"running","next":"aq status ex_01m7znrb5p… --wait 100","log":"…/aq/logs/ex_01m7znrb5p….log"}
$ aq run --wait 0 -- ./test.sh
{"id":"ex_01m7znrb7z…","status":"queued","next":"aq status ex_01m7znrb7z… --wait 100"}
```

`--human` adds the details: what a task waits for and where its estimate came from.

```console
$ aq status --human
dirs       config …/aq/config.toml  state …/aq
tasks      running 1   queued 1
resources  CPU 40%   mem 33%   disk 92%   phones 0%   simulators 0
ex_01m7znrb5p…  running     ./build.sh
    booked heavy true mem 11MB  timeout 1800s  estimate from measurements
    running 1s  process group 41827 alive  runner alive
ex_01m7znrb7z…  queued      ./test.sh
    booked heavy true mem 11MB  timeout 1800s  estimate from measurements
    queued 1s  waiting for heavy slot  runner alive
```

### Exit codes

Grouped by what the caller should do next. When several ids are queried together, the one that needs the most attention wins.

| Code | Meaning | Next step |
| --- | --- | --- |
| 0 | Done | Continue |
| 1 | The command failed | Read `log` and fix the code |
| 2 | Not finished yet | Run the `next` command to keep waiting |
| 3 | Wrong usage | Fix the call |
| 4 | Retryable | Submit or borrow again as is |
| 5 | Needs a human | Pass `message` on to the user |

## Configuration

Optional. `~/.config/aq/config.toml` (or `$XDG_CONFIG_HOME/aq/config.toml`):

```toml
heavy_slots = 2          # heavy tasks at the same time
mem = "28G"              # memory aq may hand out; default 3/4 of RAM
sim_slots = 4            # iOS simulators + Android emulators at once; default one per 8 GB of RAM
disk_floor = "50G"       # keep at least this much disk free
nice = 10                # CPU priority of everything aq starts (0-20, 0 = off)
trial_runs = false       # experimental: when memory is short, start commands of unknown size one at a time and book what they really use
slim_sims = false        # experimental: lend iOS simulators with about 100 background services off (about half the memory of a full one in the two side-by-side samples so far). Reminders, widgets, Live Activities, Spotlight indexing, HealthKit and WatchConnectivity do not work on them; `aq hold ios-sim+stock` still gives a full one
clone_sims = false       # experimental: the first loan of a model and iOS version keeps a booted-once seed, and later loans are copied from it instead of created from scratch. A new seed is tried first: aq opens a few system apps on a copy to make sure copies do not share data. `aq hold ios-sim+fresh` still creates one from scratch. A seed takes a few hundred MB to 2G; it is deleted after 14 days unused, when the disk is below disk_floor, or when this is off
# Before going back to an older aq, delete the slim_sims and clone_sims lines, even if they say false: older versions refuse keys they do not know, and then every aq command fails. If clone_sims was on, set it to false first and wait until aq.log says the seeds are deleted: older versions do not clean them up

[ios-sim]
model = "iPhone 17 Pro"   # default model; a hold can ask for another with ios-sim:<model>

[android-emu]
avd = "Pixel_8_API_35"   # default image, model and RAM for the AVD aq creates for each hold

[ios-device]
ids = ["00008150-…"]     # only devices listed here are ever lent
```

## How it works

```mermaid
flowchart LR
    A["agent A<br/>aq run -- ./build.sh"] --> F
    B["agent B<br/>aq run -- ./test.sh"] --> F
    C["agent C<br/>aq hold ios-sim"] --> F
    F{"room for it?<br/>memory · disk · heavy slots · simulators"}
    F -- yes --> R["start the command /<br/>lend a fresh device"]
    F -- no --> Q["queue and report<br/>what it waits for"]
    Q -. "something is freed" .-> F
```

- No daemon: every `aq` process works on one SQLite ledger under `~/.local/state/aq/`.
- Resource needs come from past runs of the same command in the same repository. A command seen for the first time starts right away as a light task and is reclassified as heavy while it runs if it turns out to be.
- If the code (as git sees it: tracked changes, untracked files that are not ignored, registered submodules) changed while a command ran, its result carries `content_changed: true`.
- A borrowed device that is not returned is reclaimed automatically; the rules are in the code.

## What aq runs

aq only runs what an agent asks it to:

- `aq run`: the given command, in its own process session, once there is room for it.
- A command that starts with `agb` ([agent-build](https://github.com/xiatiandeairen/agent-build)): `agb slots for …` first, to learn which build slot it needs. It builds nothing. If `agb` cannot answer, the command is let through as usual.
- Code fingerprint: read-only `git` commands (`rev-parse`, `diff HEAD`, `ls-files`, `submodule status`) in the working directory, to tell whether the code changed while a command ran.
- `aq hold`: `xcrun simctl` to create, boot and delete simulators (with `slim_sims`, aq also writes the simulator's launchd disable list under `/private/var/tmp` before the first boot, reads it back, and removes it with the simulator; with `clone_sims`, aq keeps a shut-down seed simulator in its state directory, copies it for each loan, replaces the seed's UDID in the copy's data before the first boot, and flushes leftover database WALs with the system `sqlite3`); the Android SDK `avdmanager`, `emulator` and `adb` to create, run and delete one AVD per emulator hold (kept under aq's state directory); read-only `xcrun devicectl list devices` and `adb devices -l` to find real devices; `agent-browser` to open and close browser sessions. A `desktop` hold only hands out a session name.

## Privacy

aq runs locally, does not send telemetry and makes no network requests of its own. Network traffic comes only from the commands and tools it runs for agents.

## FAQ

<details>
<summary><b>Does aq intercept commands my agents run directly?</b></summary>

No. aq only schedules what is submitted through `aq run` and `aq hold`. Anything else runs as usual; aq only counts the memory and disk it uses when deciding what to admit next.
</details>

<details>
<summary><b>Does it work on Linux or Windows?</b></summary>

No. aq reads processes through macOS `libproc` and manages simulators with `simctl`, so it runs on macOS only.
</details>

<details>
<summary><b>What happens if an agent forgets to release a device?</b></summary>

aq reclaims it when the borrower's process is gone, when the device sits idle, or when the hold passes the lending limit, and reports it as `reclaimed`. That is a safety net; agents should still call `aq release`.
</details>

<details>
<summary><b>Will aq lend the iPhone I use every day?</b></summary>

Only if you list it under `[ios-device] ids` in the config. Connected devices that are not listed are never lent; aq shows a config snippet so you can decide.
</details>

<details>
<summary><b>Where are the logs and state?</b></summary>

Under `~/.local/state/aq/` (or `$XDG_STATE_HOME/aq/`). Each `aq run` result includes the path of its log, and `aq status --human` prints the config and state directories in use.
</details>

## Contributing

Issues and pull requests are welcome. Before sending a change:

- Run `just check`: format, clippy, tests and size limits must all pass.
- Behavior that must keep holding is guarded by the rules in [`.agents/verify/constraints/`](.agents/verify/constraints/).
- Read [`AGENTS.md`](AGENTS.md) (Chinese) for the scope (what aq does and does not own) and the hard constraints.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
