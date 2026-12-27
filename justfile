# 统一检查入口：格式、lint、单元、契约、存储、验收、红区、文件大小、发版的版本规则。改完代码跑 `just check`，全绿才算完成。
check: fmt clippy test guard size release-test

fmt:
    cargo fmt --all --check

clippy:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

# 红区：同一改动里既动实现又删改验收断言要人确认
guard:
    scripts/guard.sh

size:
    scripts/check-size.sh

# 发版的版本规则（RELEASING.md）：临时 git 仓库里算版本号，不联网
release-test:
    scripts/release-test.sh

# 发版前实机演练用：真 simctl 建删一台模拟器（约 30–45 秒）
drill-sim:
    cargo test --test contracts simulator_real_xcrun -- --ignored

# 装在 PATH 里的 agb 还答得出槽名（装了新的 agb 或 aq 之后跑）：答不出时同项目的编译退回到在 agb 里等，aq 不报错
drill-agb:
    cargo test --test contracts installed_agb -- --ignored

# 长测试（M3：30 天记录按 1000 倍速回放，约 45 分钟）。先编译，再直接运行测试程序
m3:
    #!/usr/bin/env bash
    set -euo pipefail
    bin=$(cargo test --test acceptance --no-run --message-format=json | jq -r 'select(.target.name == "acceptance" and .executable != null) | .executable')
    "$bin" replay_full_month_at_1000x --ignored

# 发版（规范见 RELEASING.md）：just release [patch|minor]，默认只预览；确认后加 --yes。直接运行，不经 aq run
release *args:
    scripts/release.sh {{args}}

# 安装到 ~/.local/bin/aq（会覆盖旧版 aq）
install:
    cargo install --path . --root ~/.local --locked --force
