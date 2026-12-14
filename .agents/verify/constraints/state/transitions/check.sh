#!/bin/sh
# 规则 state/transitions：
#   1. ast-grep：改 executions、holds 状态（UPDATE … SET … status =、INSERT INTO）的 SQL 字面量只在 allow.txt 列的文件里。
#   2. 存储测试：每个写状态的函数 × 每个起始状态 × 每个目标值，结果都在箭头表里，且每个箭头都有函数走得到；撤销和自然结束抢写只生效一个。
# 退出码：0 过；1 拦；2 检查出错。两部分都跑，2 优先于 1。
d=$(dirname "$0")
python3 -I "$d/../../../lib/sg-scan.py" state/transitions "$d/rule-ast-grep.yml" "$d/allow.txt" src crates; a=$?
sh "$d/../../../lib/named-tests.sh" state/transitions --test storage -- transitions::store_transitions_follow_the_arrows transitions::cancel_and_finish_race_writes_once terminal_status_immutable; b=$?
for r in $a $b; do [ "$r" -eq 2 ] && exit 2; done
[ "$a" -eq 0 ] && [ "$b" -eq 0 ] && exit 0
exit 1
