#!/bin/sh
# 约束 release/version-rule：跑 scripts/release-test.sh（临时 git 仓库 + 假 gh，release.sh --plan），再逐个核对点名的情形是 ok。
# 退出码：0 过；1 拦（有情形不符合、没执行或被删）；2 检查出错（测试脚本跑不起来）。
name=release/version-rule
out=$(bash scripts/release-test.sh 2>&1); rc=$?
[ "$rc" -eq 2 ] && { echo "$name: scripts/release-test.sh 跑不起来" >&2; printf '%s\n' "$out" >&2; exit 2; }
bad=""
for t in \
  "feat and fix only -> patch" "patch without the next milestone only warns" "breaking refuses a patch" \
  "breaking closes the milestone" "minor names the goal" "explicit version in the same line still refused" \
  "minor without its milestone refused" "milestone without a goal refused" "1.0.0 with its milestone" \
  "breaking in the newest of many commits is seen" "baseline only gained lines -> patch" \
  "baseline lost a line, unmarked -> patch refused" "baseline change judged not breaking" \
  "baseline change shipped as minor" "nothing since the tag refused" \
  "explicit version past the line must end in .0" "not-breaking does not excuse marked commits" \
  "notes flag without a file refused" "BREAKING-CHANGE footer is seen" "type! subject is seen" \
  "baseline line starting with - removed is seen" "huge commit body without a mark -> patch"; do
  printf '%s\n' "$out" | grep -qxF "ok    $t" || bad="$bad
$t"
done
if [ -n "$bad" ] || [ "$rc" -ne 0 ]; then
  echo "$name: 版本规则的情形没有全部通过"
  printf '%s\n' "$bad" | sed '/^$/d' | LC_ALL=C sort
  printf '%s\n' "$out" | grep -A8 '^FAIL' | head -40
  exit 1
fi
echo "$name: ok (22 cases)"
