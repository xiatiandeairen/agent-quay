#!/bin/bash
# 发版，规范见 RELEASING.md。默认只预览（版本号、依据、变更说明、要做的步骤），不改任何东西。
#   scripts/release.sh [patch|minor|<版本号>] [--notes 文件] [--not-breaking "<理由>"] [--plan | --local | --yes]
# patch（默认）：两个节奏点之间的交付，升修订号。有破坏性变更时拒绝，要先收口节奏点。
# minor：收口节奏点，升次版本号。GitHub 上要有同名、未关闭、写了目标的 milestone（如 0.7.0）。
# <版本号>：只在跨主版本（如 1.0.0）时用；修订号为 0 的版本同样要有同名 milestone。
# 破坏性变更的依据（两者任一）：上一个 tag 以来提交里的 "BREAKING CHANGE:"（或 "BREAKING-CHANGE:"、标题 "feat!:"）；接口基线 tests/acceptance/interface.txt 有删改的行。
#   基线有删改、提交里没标：发 minor，或者判断过不是破坏性变更（如只改了帮助文案）时用 --not-breaking "<理由>"。
# --plan：只打印算出的版本和依据，不联网改东西、不查分支（测试用）；退出码 0 可发，1 被拒。
# --local：改版本号、提交、打 tag、构建安装包，不推送、不发 GitHub Release、不改 tap（用来验证）。
# --yes：再推送 main 和 tag、发 GitHub Release、关闭 milestone、更新 tap 公式。tap 检出位置默认是 ../homebrew-tap，可用 AQ_TAP_DIR 改。
# RELEASE_GH 可换掉 gh（测试用）。直接运行，不要经 aq run：just check 里的 nice 测试在 aq 下必然失败（见 AGENTS.md 的坑）。
set -euo pipefail
cd "$(dirname "$0")/.."

die() { echo "release: $*" >&2; exit 1; }
gh_() { "${RELEASE_GH:-gh}" "$@"; }
want=patch notes_file="" mode=preview not_breaking=""
while [ $# -gt 0 ]; do
  case "$1" in
    --yes) mode=publish ;;
    --local) mode=local ;;
    --plan) mode=plan ;;
    --notes) notes_file="${2:-}"; [ -n "${notes_file}" ] || die "--notes needs a file"; shift ;;
    --not-breaking) not_breaking="${2:-}"; [ -n "${not_breaking}" ] || die "--not-breaking needs a reason"; shift ;;
    -h|--help) sed -n '2,12p' "$0"; exit 0 ;;
    -*) die "unknown option $1" ;;
    *) want="$1" ;;
  esac
  shift
done
tap_dir="${AQ_TAP_DIR:-../homebrew-tap}"
baseline=tests/acceptance/interface.txt

# ---------- 现状 ----------
if [ "${mode}" != plan ]; then
  [ "$(git branch --show-current)" = main ] || die "not on main"
  git fetch -q origin
  [ -z "$(git rev-list HEAD..origin/main)" ] || die "main is behind origin/main; pull first"
fi
last=$(git describe --tags --abbrev=0 --match 'v[0-9]*')
cur=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
[ "v${cur}" = "${last}" ] || die "Cargo.toml says ${cur} but the last tag is ${last}"
range="${last}..HEAD"
[ -n "$(git rev-list "${range}")" ] || die "no commits since ${last}"
IFS=. read -r major minor patch <<EOF
${cur}
EOF

# ---------- 破坏性变更的依据 ----------
# 逐个提交读正文，不用 `git log | grep -q`：pipefail 下 grep 提前退出会让 git log 收到 SIGPIPE，整条判成"没有"
breaking=""
for c in $(git rev-list --reverse "${range}"); do
  msg=$(git log -1 --format=%B "${c}")
  lines=$(printf '%s\n' "${msg}" | sed -n 's/^BREAKING[ -]CHANGE: *//p')
  if [ -z "${lines}" ]; then lines=$(printf '%s\n' "${msg%%$'\n'*}" | sed -n 's/^[a-z]*\(([^)]*)\)\{0,1\}!: */(subject) /p'); fi
  [ -z "${lines}" ] || breaking="${breaking}$(printf '%s\n' "${lines}" | sed "s/^/$(git rev-parse --short "${c}") /")
"
done
base_changed=""
if git cat-file -e "${last}:${baseline}" 2>/dev/null; then
  deleted=$(git diff --numstat "${last}" HEAD -- "${baseline}" | cut -f2)
  if [ -n "${deleted}" ] && [ "${deleted}" != 0 ]; then
    base_changed=$(git diff -U0 "${last}" HEAD -- "${baseline}" | sed -n '/^@@/,$p' | grep '^-' || true)
  fi
fi

# ---------- 算版本号 ----------
case "${want}" in
  patch) next="${major}.${minor}.$((patch + 1))" ;;
  minor) next="${major}.$((minor + 1)).0" ;;
  *)
    echo "${want}" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || die "want patch, minor or a version like 1.0.0, got ${want}"
    [ "$(printf '%s\n%s\n' "${cur}" "${want}" | sort -t. -k1,1n -k2,2n -k3,3n | tail -1)" = "${want}" ] && [ "${want}" != "${cur}" ] \
      || die "${want} is not newer than ${cur}"
    next="${want}"
    # 跨到新的版本线只能落在 .0 上，否则会绕过破坏性变更和 milestone 两条检查
    case "${next}" in "${major}.${minor}."*) ;; *.0) ;; *) die "${next} starts a new line, so it must end in .0 (e.g. $(echo "${next}" | cut -d. -f1-2).0)" ;; esac
    ;;
esac
IFS=. read -r nmajor nminor npatch <<EOF
${next}
EOF
same_line=$([ "${nmajor}.${nminor}" = "${major}.${minor}" ] && echo 1 || true)

echo "aq ${cur} -> ${next}; $(git rev-list --count "${range}") commits since ${last}"
[ -z "${breaking}" ] || { echo "breaking changes marked in commits:"; printf '%s' "${breaking}" | sed 's/^/  /'; }
[ -z "${base_changed}" ] || { echo "interface baseline ${baseline}: lines removed or changed since ${last}:"; printf '%s\n' "${base_changed}" | sed 's/^/  /'; }
if [ -n "${same_line}" ]; then
  [ -z "${breaking}" ] || die "breaking changes cannot ship in a patch release; close the milestone instead: just release minor"
  if [ -n "${base_changed}" ] && [ -z "${not_breaking}" ]; then
    die "the interface baseline lost or changed lines; release minor, or if none of it breaks callers: --not-breaking \"<reason>\""
  fi
  [ -z "${not_breaking}" ] || echo "not breaking, as stated: ${not_breaking}"
fi

# ---------- 节奏点 ----------
repo=$(gh_ repo view --json nameWithOwner -q .nameWithOwner)
open_ms=$(gh_ api "repos/${repo}/milestones?state=open&per_page=100" --jq '.[] | "\(.title)\t\(.number)\t\(.open_issues)\t\(.description // "")"')
ms_line() { printf '%s\n' "${open_ms}" | awk -F '\t' -v t="$1" '$1 == t' | head -1; }
ms_num="" goal=""
if [ "${npatch}" = 0 ]; then
  m=$(ms_line "${next}")
  [ -n "${m}" ] || die "no open milestone ${next}; set its goal first: gh api repos/${repo}/milestones -f title=${next} -f description='<goal>'"
  ms_num=$(printf '%s' "${m}" | cut -f2)
  goal=$(printf '%s' "${m}" | cut -f4)
  [ -n "${goal}" ] || die "milestone ${next} has no goal; write one sentence in its description"
  echo "closes milestone ${next}: ${goal}"
  open_issues=$(printf '%s' "${m}" | cut -f3)
  [ "${open_issues}" = 0 ] || echo "note: milestone ${next} still has ${open_issues} open issues; they stay open and move nowhere"
else
  upcoming="${major}.$((minor + 1)).0"
  m=$(ms_line "${upcoming}")
  if [ -n "${m}" ]; then echo "toward milestone ${upcoming}: $(printf '%s' "${m}" | cut -f4)"; else echo "note: no open milestone ${upcoming}; set the next goal"; fi
fi
echo "next=${next}"
[ "${mode}" != plan ] || exit 0

# ---------- 变更说明 ----------
dist="target/dist"
mkdir -p "${dist}"
notes="${dist}/notes-${next}.md"
if [ -n "${notes_file}" ]; then
  cp "${notes_file}" "${notes}"
else
  {
    [ -z "${goal}" ] || printf 'Milestone %s: %s\n\n' "${next}" "${goal}"
    section() { # 标题 提交类型
      local lines
      lines=$(git log "${range}" --reverse --format=%s | sed -n "s/^$2: /- /p")
      [ -z "${lines}" ] || printf '### %s\n%s\n\n' "$1" "${lines}"
    }
    [ -z "${breaking}" ] || printf '### Breaking\n%s\n\n' "$(printf '%s' "${breaking}" | sed 's/^[0-9a-f]* /- /')"
    [ -z "${not_breaking}" ] || printf 'Interface baseline changed, not breaking: %s\n\n' "${not_breaking}"
    section Added feat
    section Fixed fix
    section Performance perf
  } > "${notes}"
fi

echo "----- release notes (${notes}) -----"
cat "${notes}"
echo "-----"
echo "--local: just check, bump 7 version fields, commit, tag v${next}, build universal ${dist}/aq-${next}-macos.tar.gz"
echo "--yes:   all of the above, then push main and v${next}, create the GitHub release${ms_num:+, close milestone ${next}}, update ${tap_dir}/Formula/aq.rb"
[ "${mode}" != preview ] || { echo "preview only; nothing changed. Edit the notes with --notes <file> if needed."; exit 0; }
[ -z "$(git status --porcelain)" ] || die "working tree is not clean; commit or stash first"
if [ "${mode}" = publish ]; then
  # 推送之后再失败就只能手工收尾：能先查的都在改任何东西之前查
  gh_ auth status >/dev/null 2>&1 || die "gh is not logged in"
  [ -d "${tap_dir}/.git" ] || die "${tap_dir} is not a git checkout"
  [ -z "$(git -C "${tap_dir}" status --porcelain)" ] || die "${tap_dir} is not clean"
  git -C "${tap_dir}" pull -q --ff-only
fi

# ---------- 改版本号、提交、打 tag ----------
just check
sed -i '' -e "/^\[workspace.package\]/,/^\[/s/^version = \"${cur}\"$/version = \"${next}\"/" \
  -e "s/version = \"${cur}\", path/version = \"${next}\", path/" Cargo.toml crates/*/Cargo.toml
sed -i '' "s/\"version\": \"${cur}\"/\"version\": \"${next}\"/" .claude-plugin/plugin.json
cargo update --workspace --offline -q
[ "$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)" = "${next}" ] || die "workspace version not bumped"
grep -q "\"version\": \"${next}\"" .claude-plugin/plugin.json || die "plugin.json not bumped"
if grep -n "version = \"${cur}\", path" Cargo.toml crates/*/Cargo.toml; then die "path dependencies still at ${cur}"; fi
git add Cargo.toml Cargo.lock crates/*/Cargo.toml .claude-plugin/plugin.json
git commit -q -m "chore: release ${next}"
git tag -a "v${next}" -m "aq ${next}"

# ---------- 构建通用二进制 ----------
for t in aarch64-apple-darwin x86_64-apple-darwin; do cargo build -q --release --locked --target "${t}"; done
lipo -create -output "${dist}/aq" target/aarch64-apple-darwin/release/aq target/x86_64-apple-darwin/release/aq
[ "$(lipo -archs "${dist}/aq")" = "x86_64 arm64" ] || die "binary is not universal: $(lipo -archs "${dist}/aq")"
[ "$("${dist}/aq" --version)" = "aq ${next} ($(git rev-parse --short=7 HEAD))" ] || die "built binary reports $("${dist}/aq" --version)"
tarball="${dist}/aq-${next}-macos.tar.gz"
tar -czf "${tarball}" -C "${dist}" aq
sha=$(shasum -a 256 "${tarball}" | cut -d' ' -f1)
echo "built ${tarball} sha256 ${sha}"
[ "${mode}" = publish ] || { echo "--local done: commit and tag v${next} are local only."; exit 0; }

# ---------- 发布 ----------
git push -q origin refs/heads/main:refs/heads/main "refs/tags/v${next}:refs/tags/v${next}"
gh_ release create "v${next}" "${tarball}" --repo "${repo}" --title "aq ${next}" --notes-file "${notes}"
[ -z "${ms_num}" ] || gh_ api -X PATCH "repos/${repo}/milestones/${ms_num}" -f state=closed >/dev/null
[ "$(curl -sfL "https://github.com/${repo}/releases/download/v${next}/aq-${next}-macos.tar.gz" | shasum -a 256 | cut -d' ' -f1)" = "${sha}" ] \
  || die "uploaded asset sha256 does not match"

formula="${tap_dir}/Formula/aq.rb"
sed -i '' -e "s|releases/download/v[0-9.]*/aq-[0-9.]*-macos.tar.gz|releases/download/v${next}/aq-${next}-macos.tar.gz|" \
  -e "s|sha256 \"[0-9a-f]*\"|sha256 \"${sha}\"|" "${formula}"
grep -q "v${next}/aq-${next}" "${formula}" && grep -q "${sha}" "${formula}" || die "failed to update ${formula}"
git -C "${tap_dir}" commit -q -am "feat: update aq to ${next}"
git -C "${tap_dir}" push -q origin HEAD
echo "released aq ${next}: https://github.com/${repo}/releases/tag/v${next}; brew upgrade aq to install"
[ -z "${ms_num}" ] || echo "milestone ${next} closed; set the next goal: gh api repos/${repo}/milestones -f title=${nmajor}.$((nminor + 1)).0 -f description='<goal>'"
