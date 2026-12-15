#!/bin/sh
# 规则 contract/interface-baseline：
#   1. 跑 interface::interface_matches_baseline：现在的帮助文本、退出码、枚举值和 tests/acceptance/interface.txt 一致。
#   2. tests/acceptance/interface.txt 相对基准提交（AQ_VERIFY_BASE；不给就是 HEAD 与 main 的分叉点）变了（含未提交的改动），
#      skills/agent-quay/SKILL.md 相对同一基准也要变；基准里还没有 tests/acceptance/interface.txt 时是首次引入，不要求。
# 退出码：0 过；1 拦；2 检查出错（编译不过、找不到基准）。
d=$(dirname "$0")
sh "$d/../../../lib/named-tests.sh" contract/interface-baseline --test acceptance -- interface::interface_matches_baseline; t=$?
[ "$t" -eq 2 ] && exit 2
if [ -n "$AQ_VERIFY_BASE" ]; then
  base=$(git rev-parse --verify -q "$AQ_VERIFY_BASE^{commit}") || { echo "contract/interface-baseline: 找不到基准 $AQ_VERIFY_BASE" >&2; exit 2; }
else
  base=$(git merge-base HEAD main 2>/dev/null) || { echo "contract/interface-baseline: 找不到 HEAD 与 main 的分叉点" >&2; exit 2; }
fi
# 直接比内容：git diff <提交> 会把还没 git add 的新文件当成已删除
same() { git show "$base:$1" 2>/dev/null | cmp -s - "$1"; }
if git cat-file -e "$base:tests/acceptance/interface.txt" 2>/dev/null && ! same tests/acceptance/interface.txt; then
  if same skills/agent-quay/SKILL.md; then
    echo "contract/interface-baseline: tests/acceptance/interface.txt 相对 ${base} 变了，skills/agent-quay/SKILL.md 没改"
    exit 1
  fi
fi
exit "$t"
