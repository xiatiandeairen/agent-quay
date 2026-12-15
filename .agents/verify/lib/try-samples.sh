#!/bin/sh
# 用约束目录里的样例测这条约束的检查：逐个把样例补丁打到工作区、跑 constraint.yaml 的 command、还原，再和文件名里的期望比。
# 用法（在 git 顶层运行）：sh .agents/verify/lib/try-samples.sh <约束目录> [样例文件名...]
# 期望：block 要退 1（样例首行写了 `expect-output: <片段>` 时输出还要含这个片段）；pass、gap 要退 0。
# 退出码：0 全部对上；1 有对不上的；2 用法错、补丁打不上或还原不了（还原不了时立刻停下，工作区要人看）。
# 前提：工作区里这条约束涉及的文件没有别人在改；样例逐个跑，不并行。
set -u
LC_ALL=C
export LC_ALL
dir=${1:?约束目录}
shift
cmd=$(sed -n 's/^command: *//p' "$dir/constraint.yaml")
[ -n "$cmd" ] || { echo "$dir: constraint.yaml 没有 command" >&2; exit 2; }
if [ $# -gt 0 ]; then list=$*; else list=$(ls "$dir/samples"); fi
fail=0
for s in $list; do
  p="$dir/samples/$s"
  want=$(printf '%s' "$s" | cut -d. -f2)
  frag=$(sed -n '1s/^expect-output: //p' "$p")
  git apply --whitespace=nowarn "$p" || { echo "$s: 补丁打不上" >&2; exit 2; }
  out=$(sh -c "$cmd" 2>&1)
  rc=$?
  git apply -R --whitespace=nowarn "$p" || { echo "$s: 还原失败，工作区停在打了补丁的状态" >&2; exit 2; }
  case "$want:$rc" in
    block:1) ok=1; [ -z "$frag" ] || printf '%s\n' "$out" | grep -qF -- "$frag" || ok=0 ;;
    pass:0|gap:0) ok=1 ;;
    *) ok=0 ;;
  esac
  if [ "$ok" = 1 ]; then
    echo "对上  $s  (退出 $rc)"
  else
    fail=1
    echo "不对  $s  (期望 $want，退出 $rc)"
    printf '%s\n' "$out" | head -8 | sed 's/^/      /'
  fi
done
exit $fail
