# 发版前实机演练

自动测试用假 simctl、假 emulator、假 agent-browser 跑，覆盖不到真设备、真会话、真编译的行为。下面这些发版前人工演练一遍，结果写进发版说明。要长期守住的约束在 `.agents/verify/constraints/`（agent-verify 规则），这里只放机器验不了的。

数据位置：账本 `${XDG_STATE_HOME:-~/.local/state}/aq/aq.db`，任务日志 `…/aq/logs/`，aq 自身日志 `…/aq/aq.log`，配置 `${XDG_CONFIG_HOME:-~/.config}/aq/config.toml`。真 simctl 建删一台：`just drill-sim`；整月负载回放：`just m3`。

| 场景 | 实机怎么做 | 预期 |
|---|---|---|
| 前台的 `aq run` 被杀 | 真实 Claude Code 会话里提交后按 Esc、关会话 | 任务照常跑完，`aq status <id>` 拿得到结果；执行进程的父进程是 1 |
| 轻任务跑起来后变重 | 真实 Xcode 增量、全量编译 | 持续 ≥ 2 核满 10 秒后改记重任务、占名额、不中止；改记后只升不降 |
| 同时借 3 台 iOS 模拟器 | 真 simctl | 任何时刻最多一台在冷启动，其余 waiting `cold_start`；三台最终都借到 |
| `aq hold ios-sim` | 真 simctl | 新建并启动，名为 `aq-<账本标识>-<借用id>-1`；不写版本、机型用本机最新 iOS 和配置机型 |
| 两个非默认账本各借模拟器和浏览器会话 | 真 simctl，两个 `XDG_STATE_HOME` | 互不删对方的；某个账本建好后崩溃、没记账的半成品由它自己删；各自归还后各自删掉 |
| 默认账本收回临时账本的设备 | 隔离 HOME 下默认账本 + 临时账本，真 Android 模拟器、真 agent-browser：借用者退出、借期到 | 两种情形都收回模拟器（连同 AVD）和浏览器会话，默认账本 aq.log 写明原因；借用者在、借期没到时不动；临时账本的下一条命令把这条借用记成 reclaimed、不报错 |
| 台数上限 | 真 simctl 连借 4 + 1 台（`sim_slots` = 4） | 第 5 台 waiting `sim_slots`，归还一台删完后放行 |
| 登记的真机都不可用 | 真 iPhone 关 Wi-Fi | rejected `device_unavailable`，每台附原因，不排队；只借模拟器时不探测真机 |
| 借用者会话退出 | 真实 Claude Code 会话借了设备后退出 | 下一条 aq 命令后 reclaimed，设备删除、账号释放 |
| 闲置收回 | agent-device 操作真模拟器，再停手超过 30 分钟 | 有人用不收回；停手超阈值 reclaimed，aq.log 原因为闲置，`holds/<id>.used` 删除；只借了浏览器、桌面会话的不按闲置收回 |
| 编译命令带着借来的设备 id | 真 xcodebuild `-destination id=<UDID>` 跑过闲置阈值 | 运行期间一直 held |
| Android 实例在用的判定 | agent-device 操作真 Android 模拟器 | `adb -s emulator-<端口>` 算在用；emulator、qemu 本体不算 |
| 电脑保护 | 两次冷编同时跑，前台每 5 秒 `python3 -c 'import json'`，新旧版本各测一次 | 探针 p95 < 1 秒、最大 < 3 秒（假设，按基线校准）；编译变慢 ≤ 10%；数字记下来 |
| 账本被删、状态目录不可写 | 删账本；真实沙箱禁写状态目录 | 被删后下一条命令重建空库；不可写时退出码 5，提示具体路径 |
| 日常多会话 | 单会话改代码→编译→借模拟器和账号→装包验证→归还；两会话编同一份代码；两会话各借模拟器和账号；两会话抢同一台真机 | 没人排队时 aq 额外等待 < 1 秒；同一份代码只编一次；设备、账号不冲突；真机独占、第一个会话结束后转给第二个；归还后模拟器被删 |
