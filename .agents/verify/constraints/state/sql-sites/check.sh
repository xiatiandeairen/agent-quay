#!/bin/sh
# 约束 state/sql-sites：ast-grep 扫 src/、crates/ 的字符串字面量，写状态的 SQL 不在 allow.txt 里就拦。
# 退出码：0 过；1 拦；2 检查出错。判定见 ../../../lib/sg-scan.py。
d=$(dirname "$0")
exec python3 -I "$d/../../../lib/sg-scan.py" state/sql-sites "$d/rule-ast-grep.yml" "$d/allow.txt" src crates
