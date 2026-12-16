#!/bin/bash
# scripts/release.sh 的版本规则（RELEASING.md）：在临时 git 仓库里造提交历史，用 --plan 算版本号，配假 gh 提供 milestone。
# 退出码：0 全部符合；1 有不符合的；2 测试自己跑不起来。不联网、不碰本仓库。
set -uo pipefail
src="$(cd "$(dirname "$0")/.." && pwd)"
tmp=$(mktemp -d) || exit 2
trap 'rm -rf "${tmp}"' EXIT
fail=0

# 假 gh：repo view 给仓库名；api milestones 按 FAKE_MILESTONES（每行 标题<TAB>描述）输出 --jq 之后的格式
cat > "${tmp}/gh" <<'EOF'
#!/bin/bash
case "$1 $2" in
  "repo view") echo owner/repo ;;
  "api repos/owner/repo/milestones?state=open&per_page=100")
    n=0
    printf '%s\n' "${FAKE_MILESTONES:-}" | while IFS=$'\t' read -r t d; do
      [ -n "$t" ] || continue; n=$((n + 1)); printf '%s\t%s\t0\t%s\n' "$t" "$n" "$d"
    done ;;
  *) echo "fake gh: unexpected $*" >&2; exit 2 ;;
esac
EOF
chmod +x "${tmp}/gh"

# 新仓库：Cargo.toml 0.6.0、接口基线三行、打 v0.6.0
repo() {
  r="${tmp}/$1"; mkdir -p "${r}/scripts" "${r}/tests/acceptance"
  cp "${src}/scripts/release.sh" "${r}/scripts/"
  printf '[workspace.package]\nversion = "0.6.0"\n' > "${r}/Cargo.toml"
  printf 'aq run\naq hold\naq release\n' > "${r}/tests/acceptance/interface.txt"
  git -C "${r}" init -q -b main && git -C "${r}" add -A && c "${r}" "chore: release 0.6.0" && git -C "${r}" tag -a v0.6.0 -m v0.6.0
}
c() { git -C "$1" -c core.hooksPath=/dev/null -c user.name=t -c user.email=t@t commit -q --allow-empty -m "$2"; }
commit_file() { echo "$3" >> "$1/$2"; git -C "$1" add -A; c "$1" "$4"; }

# 期望：plan <名字> <期望退出码> <期望输出片段> -- <release.sh 参数>
plan() {
  local name=$1 want_rc=$2 frag=$3; shift 4
  out=$(cd "${r}" && RELEASE_GH="${tmp}/gh" bash scripts/release.sh --plan "$@" 2>&1); rc=$?
  if [ "${rc}" = "${want_rc}" ] && printf '%s\n' "${out}" | grep -qF -- "${frag}"; then echo "ok    ${name}"
  else echo "FAIL  ${name}: want exit ${want_rc} with '${frag}', got exit ${rc}:"; printf '%s\n' "${out}" | sed 's/^/      /'; fail=1; fi
}
MS=$'0.7.0\tLedger without migrations; release rules guarded'

repo feat; c "${r}" "feat: a"; c "${r}" "fix: b"
FAKE_MILESTONES="${MS}" plan "feat and fix only -> patch" 0 "next=0.6.1" --
FAKE_MILESTONES="" plan "patch without the next milestone only warns" 0 "no open milestone 0.7.0" --

repo brk; c "${r}" "feat: a"; c "${r}" $'feat: b\n\nBREAKING CHANGE: hold needs --for'
FAKE_MILESTONES="${MS}" plan "breaking refuses a patch" 1 "breaking changes cannot ship in a patch" --
FAKE_MILESTONES="${MS}" plan "breaking closes the milestone" 0 "next=0.7.0" -- minor
FAKE_MILESTONES="${MS}" plan "minor names the goal" 0 "closes milestone 0.7.0: Ledger without migrations" -- minor
FAKE_MILESTONES="${MS}" plan "explicit version in the same line still refused" 1 "breaking changes cannot ship" -- 0.6.5
FAKE_MILESTONES="" plan "minor without its milestone refused" 1 "no open milestone 0.7.0" -- minor
FAKE_MILESTONES=$'0.7.0\t' plan "milestone without a goal refused" 1 "has no goal" -- minor
FAKE_MILESTONES=$'1.0.0\tFirst outside user' plan "1.0.0 with its milestone" 0 "next=1.0.0" -- 1.0.0
FAKE_MILESTONES=$'0.7.0\tx\n0.7.3\tx' plan "explicit version past the line must end in .0" 1 "must end in .0" -- 0.7.3
FAKE_MILESTONES="${MS}" plan "not-breaking does not excuse marked commits" 1 "breaking changes cannot ship" -- --not-breaking "only help text"
FAKE_MILESTONES="${MS}" plan "notes flag without a file refused" 1 "--notes needs a file" -- --notes

repo alt; c "${r}" $'fix: a\n\nBREAKING-CHANGE: hyphenated footer'
FAKE_MILESTONES="${MS}" plan "BREAKING-CHANGE footer is seen" 1 "breaking changes cannot ship" --
repo huge; c "${r}" "fix: huge body

$(head -c 200000 /dev/zero | tr '\0' y)"
FAKE_MILESTONES="${MS}" plan "huge commit body without a mark -> patch" 0 "next=0.6.1" --
repo bang; c "${r}" "feat(hold)!: drop --fresh"
FAKE_MILESTONES="${MS}" plan "type! subject is seen" 1 "breaking changes cannot ship" --

# pipefail 回归：标了 BREAKING 的是最新提交，后面还有超过管道缓冲（64 KiB）的旧提交正文
repo big; body=$(head -c 1200 /dev/zero | tr '\0' x)
for i in $(seq 1 80); do c "${r}" "fix: old ${i}

${body}"; done
c "${r}" $'feat: new\n\nBREAKING CHANGE: newest commit'
FAKE_MILESTONES="${MS}" plan "breaking in the newest of many commits is seen" 1 "breaking changes cannot ship in a patch" --

repo base; commit_file "${r}" tests/acceptance/interface.txt "aq top" "feat: add aq top"
FAKE_MILESTONES="${MS}" plan "baseline only gained lines -> patch" 0 "next=0.6.1" --
repo base2; sed -i '' 's/^aq hold$/aq borrow/' "${r}/tests/acceptance/interface.txt"; git -C "${r}" add -A; c "${r}" "feat: rename hold"
FAKE_MILESTONES="${MS}" plan "baseline lost a line, unmarked -> patch refused" 1 "interface baseline lost or changed lines" --
FAKE_MILESTONES="${MS}" plan "baseline change judged not breaking" 0 "next=0.6.1" -- --not-breaking "help wording only"
FAKE_MILESTONES="${MS}" plan "baseline change shipped as minor" 0 "next=0.7.0" -- minor
repo base3; printf 'aq run\n--flag\naq hold\n' > "${r}/tests/acceptance/interface.txt"; git -C "${r}" add -A; c "${r}" "chore: base"; git -C "${r}" tag -f -a v0.6.0 -m v0.6.0 >/dev/null
sed -i '' '/^--flag$/d' "${r}/tests/acceptance/interface.txt"; git -C "${r}" add -A; c "${r}" "feat: drop flag"
FAKE_MILESTONES="${MS}" plan "baseline line starting with - removed is seen" 1 "interface baseline lost or changed lines" --

repo none
FAKE_MILESTONES="${MS}" plan "nothing since the tag refused" 1 "no commits since v0.6.0" --

exit "${fail}"
