#!/bin/sh
# 约束 contract/top-json-matches-status：跑一条验收测试，同一个账本先后读 aq status 和 aq status --top --json 再逐项对比（真进程）。
# 退出码：0 过；1 拦（点名的测试失败、被忽略或没执行）；2 检查出错（编译不过）。判定见 ../../../lib/named-tests.sh。
exec sh "$(dirname "$0")/../../../lib/named-tests.sh" contract/top-json-matches-status --test acceptance -- \
  top::json_tasks_and_wait_reasons_match_status
