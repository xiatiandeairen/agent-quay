#!/bin/sh
# 规则 safety/no-shell-run：跑「参数原样执行、shell 语法不被解释」的验收测试。
# 退出码：0 过；1 拦（任一点名测试失败、被忽略或没执行）；2 检查出错（编译不过）。判定见 ../../../lib/named-tests.sh。
exec sh "$(dirname "$0")/../../../lib/named-tests.sh" safety/no-shell-run --test acceptance -- \
  run::shell_syntax_in_argv_is_not_interpreted fingerprint::odd_cwd_and_argv_run_verbatim run::shell_pipeline_is_one_task
