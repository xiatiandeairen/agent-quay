#!/bin/sh
# 跑点名的 cargo 测试，逐个核对它自己的结果行。供各规则的 check.sh 调用。
# 用法：named-tests.sh <规则名> <cargo test 的参数...> -- <测试路径>...
#   例：named-tests.sh lease/x -p aq-core --lib -- admit::invariant_tests::devices_and_accounts_are_exclusive
# 退出码：0 过；1 拦（点名的测试失败、被忽略，或没有执行：改名、删除、过滤掉）；2 检查出错（编译失败、cargo 没跑起来）。
# 判定看每个点名测试自己的 `test <路径> ... ok` 行，不看总数：总数对不上改名、换测试的情形。
set -u
LC_ALL=C
export LC_ALL
rule=$1
shift
cargs=""
while [ $# -gt 0 ] && [ "$1" != -- ]; do
  cargs="$cargs $1"
  shift
done
if [ "${1:-}" != -- ] || [ $# -lt 2 ]; then
  echo "$rule: named-tests.sh 用法不对" >&2
  exit 2
fi
shift
# shellcheck disable=SC2086
out=$(cargo test $cargs -- --exact "$@" 2>&1)
if ! printf '%s\n' "$out" | grep -q '^test result: '; then
  echo "$rule: cargo test 没有跑起来（编译失败或参数错）"
  printf '%s\n' "$out" | grep -E '^(error|warning: unused)' | head -20
  exit 2
fi
bad=""
for t in "$@"; do
  line=$(printf '%s\n' "$out" | grep -F "test $t ... " | head -1)
  case "$line" in
    "test $t ... ok") ;;
    "") bad="$bad
$t 没有执行（改名、删除或被过滤）" ;;
    *) bad="$bad
$t ${line##* ... }" ;;
  esac
done
if [ -n "$bad" ]; then
  echo "$rule: 守这条规则的测试没有全部通过"
  printf '%s\n' "$bad" | sed '/^$/d' | LC_ALL=C sort
  printf '%s\n' "$out" | sed -n '/^---- /,/^failures:$/p' | head -40
  exit 1
fi
echo "$rule: ok ($# tests)"
