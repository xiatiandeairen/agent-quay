#!/bin/sh
# 约束 safety/no-shell-spawn：ast-grep 扫 src/、crates/ 下全部 .rs，非测试代码里 Command::new("sh"|"bash"|"zsh"…)、
# .arg("-c")、.args([… "-c" …]) 都拦；豁免注释 ast-grep-ignore 不算数。
# 退出码：0 过；1 拦；2 检查出错。判定见 ../../../lib/sg-scan.py。
d=$(dirname "$0")
exec python3 -I "$d/../../../lib/sg-scan.py" safety/no-shell-spawn "$d/rule-ast-grep.yml" - src crates
