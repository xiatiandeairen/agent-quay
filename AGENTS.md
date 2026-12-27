# aq（agent-quay）

一台 Mac 上多个 AI agent 共用的排队与借还工具。

## 职责范围

aq 只管经它提交的任务：排队、记账、借还设备和账号，不拦截其他命令。修复和分析只针对"负责"里的事；范围外的告诉用户，不改 aq 去绕。

- 负责：
  - 按历史实测估算每个任务要多少资源，项目和 agent 不用申报
  - 记账谁占着什么、还剩多少、何时收回，别的程序占用的内存和磁盘计入余量
  - 排队与放行，放不下时说明在等什么
  - 标出运行期间代码变了的结果（`content_changed`），代码以 git 看得到的内容为准
  - 借还设备和账号：模拟器、Android 实例、浏览器和桌面会话由 aq 新建和删除，真机只借配置里登记过的
  - 清理自己的记录、日志和锁
- 不负责：
  - 怎么编译、怎么测试，构建环境（架构、签名、依赖下载）：归项目，照原样执行命令
  - 编译产物和缓存的复用：归构建工具
  - 一条编译占不占编译槽、占哪个：归 agb，aq 提交时问它，只用答案排队。agb 可以不装，别的命令照常（由验收测试 `works_the_same_without_agb_installed` 兜底）
  - 别的程序占用的资源：只计入余量并说明原因，不清理、不结束别人的进程
  - 用户的 `config.toml`：只读，由用户改，真机登不登记也由用户定
  - 账号的密码和登录：不存、不检查
  - 多步流程的顺序：归 agent，逐步调用
  - 在设备上操作 App：归 agent-device 等工具
  - 多台机器之间的调度：不支持

## 完成标准

`just check` 全绿才算完成。只改一块时先跑 `cargo test --test acceptance -- <模块>::`，交付前仍跑全量。

## 硬约束

- `aq-core` 不做 IO、不读时间、不起进程，要用就加 `ports` 里的 trait，由 `aq-sys` 实现（由约束 `core-pure/no-io` 兜底；crate 之间的依赖方向由 Cargo 兜底）。
- 业务判断放在 `aq-core`，`aq-store`、`aq-sys` 只做存取和外部调用（无检查）。
- 每次状态变化调用 `ctx.log_transition`（无检查）。
- 改状态只走 `aq-store` 里带原状态条件的函数（数据库触发器只兜「终态再改」，倒退无检查）。
- 列出进行中的执行用两次等值查询，不写 `status IN (...)`（无检查）。
- 对外命令、输出、退出码变了，同一个提交里改 `skills/agent-quay/SKILL.md`，并在提交正文写一行 `BREAKING CHANGE: <调用方要改什么>`；破坏性变更只能进次版本号（版本规则见 RELEASING.md，由 `scripts/release.sh` 和 `just check` 里的 `scripts/release-test.sh` 兜底）。
- 要长期守住的约束写成 `.agents/verify/constraints/` 里的规则（用 agent-verify 落地和执行）。
- 不用 `unwrap`/`expect`/`panic`，文件不超过 400 行、函数不超过 60 行（由 clippy 和 `scripts/check-size.sh` 兜底）。
- 账本结构只改 `crates/aq-store/schema.sql`，不写迁移：结构变了，升级后旧账本整个清空重建（1.0 之前，见 RELEASING.md；由规则 store/rebuild-on-schema-change 兜底）。

## 决策偏好

- 崩溃安全靠操作系统和数据库事务，不靠约定。
- 只依赖能观测的事实，不依赖不准的预估。
- 贴合现有工作方式：agent 不必先 commit，也不必改构建位置。

## 先问人

- 同一改动里既改实现又改已有验收断言时，断言改动单独提交，交给人确认（由 `scripts/guard.sh` 兜底）。

## 做什么读什么

| 任务 | 读 |
| --- | --- |
| 改对外命令、输出、退出码 | skills/agent-quay/SKILL.md |
| 排查卡住、被收回 | 先跑 `aq status --human`（在等什么、正在用的状态目录），再按执行或借用的 id 搜状态目录里的 `aq.log` |
| 本机换成当前代码的 aq | `just install` |
| 发版（只在用户说发版时） | RELEASING.md；`just release [minor]` 先预览，用户确认后加 `--yes` |
| 出方案、加机制、改架构 | `.agents/context/decisions.md` |

## 经验教训

- 刚 `git init` 或还没提交时：guard 直接跳过，红区不生效；新检出要用 `ln -sf ../../scripts/pre-commit .git/hooks/pre-commit` 装上钩子。
- 用 `aq run` 跑本仓库测试时：测试进程继承了 nice 10、降不回去，`protect::nice_config_zero_and_out_of_range` 必然失败；验它就直接 `cargo test`。
- 机器忙时跑全量：按 CPU 和计时判断的测试（`reclass::`、`realworld::` 等）会失败，单独重跑再下结论。
