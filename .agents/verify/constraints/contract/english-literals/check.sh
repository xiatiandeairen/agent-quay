#!/bin/sh
# 约束 contract/english-literals：ast-grep 扫 src/、crates/ 下全部 .rs 的字符串字面量（含宏参数里的），
# 非测试代码里有中日韩文字或全角标点就拦；allow.txt 按「路径<TAB>原文」放过现存的；豁免注释 ast-grep-ignore 不算数。
# 退出码：0 过；1 拦；2 检查出错。判定见 ../../../lib/sg-scan.py。
d=$(dirname "$0")
exec python3 -I "$d/../../../lib/sg-scan.py" contract/english-literals "$d/rule-ast-grep.yml" "$d/allow.txt" src crates
