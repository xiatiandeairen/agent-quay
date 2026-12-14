#!/bin/sh
# 规则 state/at-most-once：跑崩溃、并发竞争的验收测试和终态不可改的存储测试。
# 退出码：0 过；1 拦（任一点名测试失败、被忽略或没执行）；2 检查出错（编译不过）。判定见 ../../../lib/named-tests.sh。
L="$(dirname "$0")/../../../lib/named-tests.sh"
N=state/at-most-once
sh "$L" $N --test storage -- terminal_status_immutable
a=$?
sh "$L" $N --test acceptance -- faults::crash_before_commit_reruns_once_after_commit_interrupted \
  faults::queued_runner_killed_respawned_keeps_position run::concurrent_cancels_stop_once \
  queue::cancel_racing_admission_never_leaves_running_command dbflow::release_racing_reclaim_single_end \
  faults::full_lifecycle_fields_and_terminal_immutable
b=$?
if [ $a = 2 ] || [ $b = 2 ]; then exit 2; fi
if [ $a = 1 ] || [ $b = 1 ]; then exit 1; fi
exit 0
