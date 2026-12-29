<div align="center">

<img src="assets/logo.png" width="112" alt="aq logo">

# aq

**几个 AI agent 会话共用一台 Mac，要用的东西都从同一本账里分。**

编译、模拟器、真机、浏览器和测试账号，统一记账、统一分配；<br>
每条命令要多少，按它以前实际用了多少来算，不用自己定数。

[![Release](https://img.shields.io/github/v/release/xiatiandeairen/agent-quay?color=2b7bb9)](https://github.com/xiatiandeairen/agent-quay/releases)
[![License](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue)](#许可证)
[![Platform](https://img.shields.io/badge/platform-macOS-lightgrey?logo=apple)](#环境要求)
[![Rust](https://img.shields.io/badge/rust-1.89%2B-orange?logo=rust)](Cargo.toml)
[![Homebrew](https://img.shields.io/badge/brew-xiatiandeairen%2Ftap%2Faq-fbb040?logo=homebrew)](#安装)
[![Claude Code plugin](https://img.shields.io/badge/Claude%20Code-plugin-d97757)](#claude-code-插件)

[English](README.md) · 简体中文

[快速开始](#快速开始) · [用法](#用法) · [原理](#原理) · [常见问题](#常见问题)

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

$ aq status hd_01mb0zp7zh… --wait 90                # agent C 接着等
{"id":"hd_01mb0zp7zh…","status":"held","devices":[{"type":"ios-sim","id":"45302788-…"}],"accounts":["alice"],"expires_in_s":3599}
```

<sub>aq 0.8.0 的真实输出，id、路径和几行内容已删减。为了演示，预算设成 4 GB，`build.sh` 和 `test.sh` 只占内存。编译和测试占满预算时，借模拟器和账号的 agent 等着；内存空出来后自动借到。</sub>

## 目录

- [为什么需要 aq](#为什么需要-aq)
- [特性](#特性)
- [快速开始](#快速开始)
- [安装](#安装)
- [用法](#用法)
- [配置](#配置)
- [原理](#原理)
- [aq 会运行什么](#aq-会运行什么)
- [隐私](#隐私)
- [常见问题](#常见问题)
- [参与开发](#参与开发)
- [许可证](#许可证)

## 为什么需要 aq

多个 agent 会话（Claude Code、Codex 等）在同一台机器上干活时，各自决定什么时候编译、跑测试、开模拟器，谁也看不到别人占了多少，结果一起挤上来，机器被拖垮，模拟器和测试账号互相覆盖。`aq` 是 agent 改用的一条命令，替它们记同一本账：

| 问题 | aq 怎么做 |
| --- | --- |
| 编译和模拟器抢的是同一份内存，却没人合起来算 | 两样记进同一份内存预算：编译占满时，借模拟器的等着，反过来也一样 |
| 几个编译同时跑，内存换页拖垮机器 | 按剩余内存和磁盘放行重任务，默认同时最多 2 个；macOS 报内存压力时，要内存的先排队，历来又小又快的命令除外；新命令按同类命令的历史记账 |
| 抢同一台模拟器、真机或测试账号 | 一次只借给一个会话；模拟器每次新建、一台一台启动、归还即删，默认每 8G 内存最多一台 |
| agent 写循环反复查结果 | 一条命令等结果，返回结构化状态 |

aq 按需使用：只调度经它提交的任务，不拦截任何其他命令。Docker 容器、常驻服务、git 分支和工作目录都不归它管。

一条命令第一次跑时，aq 还没有它的用量，会直接放行。几个 agent 同一时刻都跑新的重命令，这第一次可能会撞在一起；之后按实测的用量记账。

## 特性

- **不用自己定数。** 每条命令要多少 CPU、内存，按它在同一仓库里的历史实测来估。
- **每次借都是新设备。** iOS 模拟器和 Android 模拟器每次借用时新建、归还即删，浏览器会话也一样。
- **自用手机不会被借走。** 真机只借配置里登记过的。
- **自动收尾。** 借用者已退出或闲置的设备会被收回；runner 崩溃不会留下执行到一半的命令。
- **为 agent 设计。** 每个对象一行 JSON；等待时直接给出下一条可执行的 `next` 命令；退出码按调用方下一步该做什么分组。
- **没有常驻服务。** 所有 `aq` 进程共用一个 SQLite 账本，不需要维护后台进程。
- **实时仪表盘。** `aq status --top` 像 `htop` 一样显示 CPU、内存、磁盘、重任务名额、任务和借用。

## 快速开始

```bash
# 1. 安装 aq 命令
brew install xiatiandeairen/tap/aq
```

```text
# 2. 在 Claude Code 里装插件，让每个会话知道什么时候该用 aq
/plugin marketplace add xiatiandeairen/agent-quay
/plugin install agent-quay@agent-quay
```

完成后，agent 会用 `aq run -- <编译或测试>`、`aq hold ios-sim` 代替直接调用 `xcodebuild`、`simctl`。想看它们在干什么，另开一个终端运行 `aq status --top`。头几次编译看不到排队是正常的：aq 要先量出它们用多少。

其他 agent 请把 [`skills/agent-quay/SKILL.md`](skills/agent-quay/SKILL.md) 交给它，例如在 `AGENTS.md` 里引用这个文件。

## 安装

### 环境要求

- macOS（在 Apple Silicon 上测试过）
- 借 `ios-sim` 需要 Xcode；借 `android-emu` 需要 Android SDK 模拟器和 cmdline-tools（`avdmanager`）（可选）
- 借 `browser` / `desktop` 时才需要 `agent-browser` / `agent-desktop`

### Homebrew

```bash
brew install xiatiandeairen/tap/aq
```

### 从源码安装

需要 Rust 1.89 及以上：

```bash
cargo install --git https://github.com/xiatiandeairen/agent-quay --locked
```

### Claude Code 插件

插件给每个会话加上 `agent-quay` skill，让 agent 知道什么时候用、怎么用；本机没装 `aq` 时会告诉 agent 怎么装。

```text
/plugin marketplace add xiatiandeairen/agent-quay
/plugin install agent-quay@agent-quay
```

插件包含：

- `agent-quay` skill（`skills/agent-quay/SKILL.md`）：告诉 agent 什么时候、怎么调用 `aq` 的说明，本身不运行任何东西。
- 一个 SessionStart hook（`hooks/session-start.sh`）：检查 `PATH` 里有没有 `aq`；没有时往会话上下文加一行，让 agent 提醒用户运行 `brew install xiatiandeairen/tap/aq`。不安装任何东西，不改设置，不联网。

插件不带 `aq` 程序本身，也没有 MCP server，`aq` 按上面的方式另装。

## 用法

```bash
aq run -- xcodebuild -scheme App -destination 'generic/platform=iOS Simulator' build
aq status <id> --wait 60            # 接着等排队中或运行中的任务
aq hold ios-sim --account alice     # 借一台新模拟器和一个测试账号
aq release <借用id>                 # 归还
aq cancel <id>                      # 撤销排队中或运行中的任务
aq first <id>                       # 由你决定先跑哪个：排到最前（--undo 撤回）
aq status --human                   # 全机情况，给人看
aq status --top                     # 实时仪表盘，类似 htop（Ctrl-C 退出）
aq status --top --json              # 同一份内容打印一次，一个 JSON 对象，给别的程序读
```

`hold` 的设备类型：`ios-sim`、`android-emu`、`ios-device`、`android-device`、`browser`、`desktop`。要几台就把类型写几次；整组一次借到，或整组排队。模拟器可以指定系统版本和机型：`ios-sim@26.2`、`"ios-sim@26.2:iPhone 16 Pro"`、`android-emu@35:pixel_7`。配置 `slim_sims = true` 时，iOS 模拟器关掉约 100 个后台服务再借出（标着 `slim: true`），`ios-sim+stock` 要完整的。配置 `clone_sims = true` 时从种子复制（标着 `cloned: true`），`ios-sim+fresh` 要从头新建的；副本之间串了数据时，用到它的 `aq run` 和 `aq release` 结果会带 `data_shared: true`，这台的结果不可信。本机组合不出来（没装这个运行时或系统镜像、版本不支持该机型）时立即拒绝，并说明本机装了什么、缺的怎么装；aq 自己不安装任何东西。

### 输出

每条命令每个对象输出一行 JSON，按 `status`（`queued`、`running`、`ok`、`failed`、`held`、`rejected` 等）决定下一步。下面是一个 agent 提交编译、另一个提交测试时的输出（id 和路径已缩短）：

```console
$ aq run --wait 0 -- ./build.sh
{"id":"ex_01m7znrb5p…","status":"running","next":"aq status ex_01m7znrb5p… --wait 100","log":"…/aq/logs/ex_01m7znrb5p….log"}
$ aq run --wait 0 -- ./test.sh
{"id":"ex_01m7znrb7z…","status":"queued","next":"aq status ex_01m7znrb7z… --wait 100"}
```

加 `--human` 看细节：任务在等什么、资源估算从哪来。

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

### 退出码

按调用方下一步该做什么分组。多个 id 一起查时，取最需要处理的那个。

| 码 | 含义 | 下一步 |
| --- | --- | --- |
| 0 | 完成 | 继续 |
| 1 | 命令失败 | 读 `log` 修代码 |
| 2 | 还没完 | 运行 `next` 命令接着等 |
| 3 | 写法错 | 改调用 |
| 4 | 可重试 | 原样重新提交或重新借 |
| 5 | 需要人 | 把 `message` 转告用户 |

## 配置

可选。`~/.config/aq/config.toml`（或 `$XDG_CONFIG_HOME/aq/config.toml`）：

```toml
heavy_slots = 2          # 同时最多几个重任务
mem = "28G"              # aq 可分配的内存；不写时取物理内存的 3/4
sim_slots = 4            # iOS 模拟器加 Android 实例最多几台；不写时每 8G 内存一台
disk_floor = "50G"       # 磁盘至少保留这么多
nice = 10                # aq 启动的进程的 CPU 优先级（0～20，0 不降）
trial_runs = false       # 试验：内存不够时，分不出大小的命令一次放一条先跑起来，按实际用量记账
slim_sims = false        # 试验：借出的 iOS 模拟器关掉约 100 个后台服务（目前两次并排实测，内存占用都约是完整的一半）。提醒事项、小组件、实时活动、Spotlight 索引、HealthKit、WatchConnectivity 在上面用不了；要完整的写 `aq hold ios-sim+stock`
clone_sims = false       # 试验：第一次借某个机型和系统版本时留一台启动过的种子，之后从它复制，不再每次新建。新种子先试开几个系统 App，确认副本不会串数据再用。要从头新建的写 `aq hold ios-sim+fresh`。每台种子占几百 MB 到 2G，14 天没用、磁盘低于 disk_floor 或关掉开关时自动删
# 换回旧版 aq 之前，先删掉 slim_sims 和 clone_sims 这两行，写的是 false 也要删：旧版不认识的配置项一律拒绝，所有 aq 命令都会报错。开过 clone_sims 的先改成 false，等 aq.log 里写了种子已删再换，旧版不会清理种子

[ios-sim]
model = "iPhone 17 Pro"   # 默认机型；单次借用可以用 ios-sim:<机型> 换别的

[android-emu]
avd = "Pixel_8_API_35"   # aq 每次借用新建的 AVD 默认用它的镜像、机型和内存

[ios-device]
ids = ["00008150-…"]     # 只借这里登记的真机
```

## 原理

```mermaid
flowchart LR
    A["agent A<br/>aq run -- ./build.sh"] --> F
    B["agent B<br/>aq run -- ./test.sh"] --> F
    C["agent C<br/>aq hold ios-sim"] --> F
    F{"放得下吗？<br/>内存 · 磁盘 · 重任务名额 · 模拟器"}
    F -- 是 --> R["启动命令 /<br/>借出一台新设备"]
    F -- 否 --> Q["排队，并说明在等什么"]
    Q -. "有资源释放" .-> F
```

- 没有常驻服务：所有 `aq` 进程共用 `~/.local/state/aq/` 下的一个 SQLite 账本。
- 资源需求来自同一仓库里同一条命令的历史实测。第一次遇到的命令不等评估，按轻任务立即放行，真跑重了再在运行中改记为重任务。
- 命令运行期间代码（按 git 看得到的内容：已跟踪文件的改动、未忽略的新文件、登记过的子模块）有变化时，结果带 `content_changed: true`。
- 借出的设备没还时会自动收回，规则以代码为准。

## aq 会运行什么

aq 只运行 agent 让它运行的东西：

- `aq run`：轮到时在独立的进程会话里运行给定的命令。
- 以 `agb`（[agent-build](https://github.com/xiatiandeairen/agent-build)）开头的命令：先运行 `agb slots for …`，问它要用哪个编译槽，这一步不编译。`agb` 答不上来时照常放行。
- 代码指纹：在执行目录运行只读的 `git` 命令（`rev-parse`、`diff HEAD`、`ls-files`、`submodule status`），用来判断命令运行期间代码有没有变。
- `aq hold`：用 `xcrun simctl` 新建、启动、删除模拟器（开着 `slim_sims` 时，第一次启动前还在 `/private/var/tmp` 下写这台模拟器的 launchd 关停名单，启动后读回核对，删模拟器时一并删掉；开着 `clone_sims` 时，在 aq 的状态目录里留一台关着的种子，借出时复制它，并在第一次启动前把副本数据里种子的 UDID 改成副本自己的，数据库里没合并的 WAL 用系统自带的 `sqlite3` 合并）；用 Android SDK 的 `avdmanager`、`emulator` 和 `adb` 为每次借用新建、启动、删除一个 AVD（放在 aq 的状态目录里）；用只读的 `xcrun devicectl list devices` 和 `adb devices -l` 查找真机；用 `agent-browser` 开关浏览器会话。借 `desktop` 只发一个会话名。

## 隐私

aq 在本机运行，不上报任何数据，自己不发任何网络请求；网络流量只来自它替 agent 运行的命令和工具。

## 常见问题

<details>
<summary><b>agent 直接运行的命令会被 aq 拦下吗？</b></summary>

不会。aq 只调度经 `aq run`、`aq hold` 提交的任务，其他命令照常运行；aq 只在决定下一个放行谁时，把它们占用的内存和磁盘计入余量。
</details>

<details>
<summary><b>能在 Linux 或 Windows 上用吗？</b></summary>

不能。aq 用 macOS 的 `libproc` 读进程、用 `simctl` 管模拟器，只能在 macOS 上运行。
</details>

<details>
<summary><b>agent 忘了归还设备会怎样？</b></summary>

借用者的进程已经退出、设备闲置太久、或借出超过上限时，aq 会收回并报告为 `reclaimed`。这只是兜底，agent 仍然应该调用 `aq release`。
</details>

<details>
<summary><b>aq 会把我自己天天用的 iPhone 借出去吗？</b></summary>

只有在配置的 `[ios-device] ids` 里登记过才会。已连接但没登记的真机永远不借，aq 会给出一段配置片段，由你决定登不登记。
</details>

<details>
<summary><b>日志和状态存在哪？</b></summary>

在 `~/.local/state/aq/`（或 `$XDG_STATE_HOME/aq/`）下。每次 `aq run` 的结果里带有日志路径，`aq status --human` 会打印正在用的配置和状态目录。
</details>

## 参与开发

欢迎提 issue 和 pull request。提交改动前：

- 运行 `just check`：格式、clippy、测试和文件大小限制必须全部通过。
- 要长期守住的行为由 [`.agents/verify/constraints/`](.agents/verify/constraints/) 里的规则把关。
- 读 [`AGENTS.md`](AGENTS.md)，了解 aq 管什么、不管什么，以及硬约束。

## 许可证

可任选 [Apache License 2.0](LICENSE-APACHE) 或 [MIT license](LICENSE-MIT)。
