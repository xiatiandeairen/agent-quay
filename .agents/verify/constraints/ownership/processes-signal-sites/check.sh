#!/bin/sh
# 规则 ownership/processes-signal-sites：ast-grep 扫 src/ 和 crates/ 下全部 .rs，killpg、kill 调用（含宏参数里的）
# 只能出现在 allow.txt 列的文件里；豁免注释 ast-grep-ignore 不算数。
# 退出码：0 过；1 拦；2 检查出错。判定见 ../../../lib/sg-scan.py。
d=$(dirname "$0")
exec python3 -I "$d/../../../lib/sg-scan.py" ownership/processes-signal-sites "$d/rule-ast-grep.yml" "$d/allow.txt" src crates
