---
name: agent-quay
description: 在这台 Mac 上编译、跑测试，或要借 iOS/Android 模拟器、真机、浏览器、桌面会话、测试账号时使用；等待或找回自己的任务和借用时也用。
---

# aq

这台 Mac 上同时有多个 agent 在编译、测试、用设备，都经过 aq 排队和分配，机器才不会被压垮、设备才不会被抢。每个对象输出一行 JSON，按 `status` 决定下一步，带 `next` 的照着执行，带 `message` 的照它处理。常用写法都在下面，照着用；下面没有的才看 `aq <子命令> --help`。

## 怎么调用

- aq 命令单独执行、整段读输出：不接 `| tail`、`| head`，不用 `;` 接后续命令，否则退出码被吞，被拒了后面照样跑。
- 等结果用返回里的 `next`，不自己写 `sleep` 循环。`run`、`hold` 默认等 100 秒，配合 Bash 默认 120 秒超时；Bash 超时设得更长时，`--wait` 设成比它少 20 秒。`status` 不加 `--wait` 就不等。
- 同时跑几个：每个用 `--wait 0` 提交，再 `aq status <id1> <id2> --wait <秒>` 一起等。
- 上下文丢了：`aq status` 列出全机活动的任务和没还的借用；加 `--human` 看在等什么、被谁挡住。
- 写看板或脚本读全机情况：读 [dashboard-json.md](references/dashboard-json.md)。

## 跑编译或测试

`aq run -- <命令> [参数...]`，在要执行的目录里提交。命令优先用项目已有入口（`just test`、`npm run` 等）。`aq run` 不经过 shell，要用管道、`&&`、环境变量时写成仓库 `scripts/` 下的脚本，新建的脚本提交前先问用户。

| `status` | 下一步 |
| --- | --- |
| `queued`、`running` | 接着等，不下结论 |
| `ok` | 继续。带 `content_changed: true` 且你的代码在运行期间改过，才重跑 |
| `failed` | 读 `log` 里的输出修代码，`exit_code` 是命令自己的 |
| `timeout` | 看日志判断是卡住还是太慢 |
| `interrupted` | 环境问题，直接重试 |
| `rejected` | 见「等不到和被拒」 |

完成判据：每个 id 都拿到终态。不要的用 `aq cancel <id>`，返回里带 `cancel_requested: true` 时，稍后再查它停了没有。

## 借设备和账号

1. 借：`aq hold <设备>... [--account <账号>]...`，整组一次借到或整组排队；`waiting` 就照 `next` 等到 `held`。
   - 设备：`ios-sim`、`android-emu`、`ios-device`、`android-device`、`browser`、`desktop`，要几台写几次。指定系统版本写 `ios-sim@26.2`，指定机型写 `"ios-sim@26.2:iPhone 16 Pro"`，指定某台真机写 `ios-device:<id>`。
   - 要用提醒事项、小组件、实时活动、Spotlight、HealthKit、WatchConnectivity、Siri 这类系统服务时，写 `ios-sim+stock`（可接 `@版本:机型`）：默认借到的可能是关了一批后台服务的精简模拟器。
   - 要验登录、钥匙串、推送、首次安装，或发版前最后确认时，写 `ios-sim+fresh`：默认借到的可能是从种子复制的，这几样没对照验证过。两个都要就写 `ios-sim+stock+fresh`。
   - 要先编译的，编译拿到终态后再借，借期不被排队耗掉。
   - 预计超过 1 小时：加 `--for`，往长了写。到期即使在用也会收回，不能续借；只有借用期间用 `aq run` 提交、参数里写着这台设备 id 的命令，会等它跑完再收（到期 1 小时后还没排到的不再等）。`expires_in_s` 不够做完接下来的验证时，先 `aq release` 再重借。
   - 真机只借得到用户在 `~/.config/aq/config.toml` 里登记过的，没登记的可能是用户自用的。这个文件只由用户改。
2. 用：只操作返回的 `devices[].id` 和 `accounts`。
   - 设备带 `slim: true` 就是精简模拟器，哪些用不了看 `message`（全机列表里不带，用 `aq status <借用id>` 看）。测试在这些功能上失败时先换 `ios-sim+stock` 重跑，再判断是不是代码问题。
   - 设备带 `cloned: true` 是从种子复制的。结果可疑、像环境问题时，换 `ios-sim+fresh` 重跑一次再下结论。
   - `aq run`、`aq release` 或 `aq status <借用id>` 的结果带 `data_shared: true`：这台和别的副本串了数据，用它跑出的结果不可信。归还，借 `ios-sim+fresh`，把受影响的验证重跑。
   - xcodebuild 用 `-destination id=<id>`，adb 用 `-s <id>`；浏览器用 `agent-browser --session <id>`（Chrome 已开好，开关归 aq）；桌面用 `agent-desktop --session <id>`，保持默认的无窗口模式。
   - 要别的版本、机型或再多一台模拟器，都用 `aq hold` 借；本机原有的模拟器不归你用，也不自己建。
3. 还：验证结束、转去做别的，或要停下等用户时，先 `aq release <id>`，之后要用再借；子 agent 借的由它返回前自己还。完成判据：回合结束前，自己借的每个都看到了 `released`，不等 aq 自动收回。

## 插队

`aq first <id>` 把排队的任务或借用排到最前，`aq first <id> --undo` 撤回。**只有用户明确说了哪件先跑才用**，自己等得久、觉得急都不算：每插一次，别的 agent 就多等一次。

- 只改先后：不打断正在跑的，它要的东西没空出来照样等。连着插几个，最后插的在最前。
- 已经开始跑的、结束的会被拒绝（退出码 3），`message` 写着现在的状态。

## 等不到和被拒

| 输出 | 怎么办 |
| --- | --- |
| `waiting_for` 含 `disk_full` | 把还差多少 GB、需要清理磁盘告诉用户；不想等就 `aq cancel`。不绕过 aq 直接跑 |
| `waiting_for` 含 `mem_pressure` | 回落后自动开始。带 `message` 时：不再用的借用先还；aq 以外占内存大的进程列给用户，由用户决定关不关 |
| `waiting_for` 含 `build_slot` | 同一个项目的 `agb` 编译一次只跑一条，前面的结束后自动开始，接着等 |
| `blocked_by` | 排在 `<id>` 后面，接着等 |
| `usage` | 写法不对，改调用 |
| `unschedulable` | 缺系统版本或镜像：把 `message` 里的安装命令告诉用户，同意后用 `aq run -- <安装命令>` 装好再借。版本和机型配不上：换一个重借。其余等不到，告诉用户 |
| `device_unavailable` | 把 `unavailable[]` 的 `name` 和 `why` 告诉用户，请用户连上后再借 |
| `undeclared`、`config_snippet` | 有连着但没登记的真机：名字和 `config_snippet` 给用户，由用户决定登记哪台 |
| `missing` | 设备被 aq 以外的东西删了：`aq release` 后重借 |
| `device_error`、`busy` | 什么都没改，原样重试 |
| 只有 `message`、没有 `reason` | 目录不可写或被沙箱拦：把里面的路径告诉用户 |
| 找不到 aq，或没有 run、hold | 告诉用户在 aq 仓库里跑 `just install` |

退出码：0 完成；1 命令失败，读 `log`；2 还没完，接着等；3 写法错；4 原样重试；5 需要人，把 `message` 告诉用户。多个 id 一起查时取最需要处理的那个，每个的情况看各自那行。
