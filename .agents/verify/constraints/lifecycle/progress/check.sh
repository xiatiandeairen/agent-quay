#!/bin/sh
# 规则 lifecycle/progress：跑放行的属性测试（随机系统读数和队列下，久等的排头执行一定放行），
# 再跑端到端的验收测试（超过容量的执行排队、等满门槛后单独开始，aq.log 记下 admitted_alone）。
# 退出码：0 过；1 拦（任一点名测试失败、被忽略或没执行）；2 检查出错（编译不过）。两组都跑，2 优先于 1。
lib="$(dirname "$0")/../../../lib/named-tests.sh"
sh "$lib" lifecycle/progress -p aq-core --lib -- admit::invariant_tests::overdue_head_exec_runs_once_nothing_big_runs; a=$?
sh "$lib" lifecycle/progress --test acceptance -- estimate::over_capacity_queues_then_runs_alone; b=$?
for r in $a $b; do [ "$r" -eq 2 ] && exit 2; done
[ "$a" -eq 0 ] && [ "$b" -eq 0 ] && exit 0
exit 1
