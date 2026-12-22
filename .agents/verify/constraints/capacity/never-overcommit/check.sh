#!/bin/sh
# 约束 capacity/never-overcommit：跑 aq-core 里放行不变量的属性测试（随机队列、占用、系统读数各 2000 组），
# 和一条随机很难撞上的定点测试：单独放行的旁边不放试跑。
# 退出码：0 过；1 拦（测试失败、被忽略或没执行）；2 检查出错（编译不过）。判定见 ../../../lib/named-tests.sh。
exec sh "$(dirname "$0")/../../../lib/named-tests.sh" capacity/never-overcommit -p aq-core --lib -- \
  admit::invariant_tests::admission_never_overcommits \
  admit::trial_tests::no_trial_starts_next_to_a_lone_command
