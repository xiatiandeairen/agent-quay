#!/bin/sh
# 规则 ownership/processes-verified：跑「启动时间对不上不发信号、不当成借用者」的验收测试。
# 退出码：0 过；1 拦（任一点名测试失败、被忽略或没执行）；2 检查出错（编译不过）。判定见 ../../../lib/named-tests.sh。
exec sh "$(dirname "$0")/../../../lib/named-tests.sh" ownership/processes-verified --test acceptance -- \
  faults::cancel_with_runner_gone_never_signals_a_reused_group faults::cancel_with_runner_gone_stops_command_itself \
  hold::pid_reused_with_other_start_time_reclaims
