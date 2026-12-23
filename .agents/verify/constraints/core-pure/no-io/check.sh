#!/bin/sh
# 约束 core-pure/no-io：calls.py 查源码里的 IO 调用和 unsafe，deps.py 查直接依赖。在 git 顶层运行。
# 退出码：0 两样都过；1 任一样被拦；2 任一样检查出错。
d=$(dirname "$0")
python3 -I "$d/calls.py"; a=$?
python3 -I "$d/deps.py"; b=$?
if [ "$a" -gt 1 ] || [ "$b" -gt 1 ]; then exit 2; fi
[ "$a" -eq 0 ] && [ "$b" -eq 0 ]
