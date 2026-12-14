#!/bin/sh
# 规则 lifecycle/leases-bounded：跑收回判定的单元测试和收回、超时的验收测试（假 simctl、假 emulator，真进程）。
# 退出码：0 过；1 拦（任一点名测试失败、被忽略或没执行）；2 检查出错（编译不过）。判定见 ../../../lib/named-tests.sh。
L="$(dirname "$0")/../../../lib/named-tests.sh"
N=lifecycle/leases-bounded
sh "$L" $N -p aq-core --lib -- check::tests::u1_owner_exit_reclaims_even_in_use check::tests::u2_never_used_idle_at_threshold \
  check::tests::u4_default_hold_time_reclaims_in_use check::tests::declared_hold_time_replaces_default
a=$?
sh "$L" $N --test acceptance -- hold::owner_exit_reclaims_and_deletes_sim hold::pid_reused_with_other_start_time_reclaims \
  hold::idle_reclaim android::idle_reclaim_kills_instance inuse::hold_time_reclaims_device_in_use \
  browser::browser_not_idle_reclaimed_but_hold_time_closes_session faults::kill_runner_and_command_then_interrupted_and_reclaimed \
  run::timeout_kills_whole_group
b=$?
if [ $a = 2 ] || [ $b = 2 ]; then exit 2; fi
if [ $a = 1 ] || [ $b = 1 ]; then exit 1; fi
exit 0
