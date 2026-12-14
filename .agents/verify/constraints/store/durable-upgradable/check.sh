#!/bin/sh
# 规则 store/durable-upgradable：
#   1. 迁移只做加法：最新发布 tag（v* 按版本排序取最新）里的 crates/aq-store/migrations/ 每个文件，现在内容一字不差还在。
#   2. 夹具冻结：基准提交（AQ_VERIFY_BASE；不给就是 HEAD 与 main 的分叉点）里 tests/storage/fixtures/ 下的每个文件，现在一字不差还在。
#   3. 跑存储测试：新库的模式、各发布版本的账本升级（含进行中的执行和借用、同类归类补齐）、更新版本的账本被拒、强杀不留半截。
# 退出码：0 过；1 拦；2 检查出错（找不到 tag 或基准、编译不过）。
d=$(dirname "$0"); name=store/durable-upgradable; bad=0
tag=$(git tag --list 'v*' --sort=-v:refname | head -1)
[ -n "$tag" ] || { echo "$name: 找不到发布 tag" >&2; exit 2; }
if [ -n "$AQ_VERIFY_BASE" ]; then
  base=$(git rev-parse --verify -q "$AQ_VERIFY_BASE^{commit}") || { echo "$name: 找不到基准 $AQ_VERIFY_BASE" >&2; exit 2; }
else
  base=$(git merge-base HEAD main 2>/dev/null) || { echo "$name: 找不到 HEAD 与 main 的分叉点" >&2; exit 2; }
fi
frozen() { # <提交> <目录>：提交里该目录下的文件，现在内容都没变
  for f in $(git ls-tree -r --name-only "$1" -- "$2"); do
    if ! git show "$1:$f" | cmp -s - "$f"; then
      echo "$name: $f 和 $1 里的不一样（已发布的迁移、写下的夹具只能加不能改删）"; bad=1
    fi
  done
}
frozen "$tag" crates/aq-store/migrations
frozen "$base" tests/storage/fixtures
sh "$d/../../../lib/named-tests.sh" $name --test storage -- \
  new_db_is_wal_version_and_fk old_fixture_upgrades_keeping_data upgrade_backfills_family_from_argv \
  upgrade::released_v2_ledger_upgrades_keeping_inflight_work upgrade::released_v3_ledger_upgrades_keeping_inflight_work upgrade::newer_ledger_is_refused_untouched kill_mid_write_leaves_nothing; t=$?
[ "$t" -eq 2 ] && exit 2
[ "$bad" -eq 1 ] && exit 1
exit "$t"
