#!/bin/sh
# 约束 contract/skill-follows-interface：接口基线相对基准变了（含未提交的改动），SKILL.md 相对同一基准也要变。
# 基准：AQ_VERIFY_BASE，不给就是 HEAD 与 main 的分叉点；基准里还没有基线文件时不要求。在 git 顶层运行。
# 退出码：0 过；1 拦；2 找不到基准。
name=contract/skill-follows-interface
baseline=tests/acceptance/interface.txt
skill=skills/agent-quay/SKILL.md
base=$(git rev-parse --verify -q "${AQ_VERIFY_BASE:-$(git merge-base HEAD main 2>/dev/null)}^{commit}") || { echo "$name: 找不到基准 ${AQ_VERIFY_BASE:-HEAD 与 main 的分叉点}" >&2; exit 2; }
# 直接比内容：git diff <提交> 会把还没 git add 的新文件当成已删除
same() { git show "$base:$1" 2>/dev/null | cmp -s - "$1"; }
git cat-file -e "$base:$baseline" 2>/dev/null || exit 0
if ! same "$baseline" && same "$skill"; then
  echo "$name: $baseline 相对 $base 变了，$skill 没改"
  exit 1
fi
