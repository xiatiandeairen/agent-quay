#!/bin/sh
# 规则 state/truthful-status：跑退出码映射的单元测试和各种结局的验收测试（真进程、假设备）。
# 退出码：0 过；1 拦（任一点名测试失败、被忽略或没执行）；2 检查出错（编译不过）。判定见 ../../../lib/named-tests.sh。
L="$(dirname "$0")/../../../lib/named-tests.sh"
N=state/truthful-status
sh "$L" $N -p aq-core --lib -- model::tests::exit_codes_follow_doc
a=$?
sh "$L" $N --test acceptance -- run::true_ok_with_log run::exit_65_failed run::command_not_found_is_127 \
  run::timeout_kills_whole_group run::cancel_racing_natural_exit_reports_real_outcome \
  faults::kill_runner_and_command_then_interrupted_and_reclaimed faults::crash_before_commit_reruns_once_after_commit_interrupted \
  status::multi_id_wait_exit_code_by_priority fingerprint::content_changed_while_running
b=$?
if [ $a = 2 ] || [ $b = 2 ]; then exit 2; fi
if [ $a = 1 ] || [ $b = 1 ]; then exit 1; fi
exit 0
