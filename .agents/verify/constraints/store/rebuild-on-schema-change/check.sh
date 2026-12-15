#!/bin/sh
# 约束 store/rebuild-on-schema-change：跑点名的存储测试，逐个核对结果行。
#   版本跟着 schema.sql、旧版本和其他版本的账本清空重建并报告、空库和当前版本不动、新库就是 schema.sql 的结构、强杀不留半截。
# 退出码：0 过；1 拦（点名的测试失败、被忽略或没执行）；2 检查出错（编译不过、cargo 没跑起来）。
d=$(dirname "$0")
exec sh "$d/../../../lib/named-tests.sh" store/rebuild-on-schema-change --test storage -- \
  rebuild::schema_version_follows_schema_sql rebuild::older_ledger_is_rebuilt rebuild::other_version_is_rebuilt_too \
  rebuild::fresh_and_current_ledgers_are_kept schema_matches_schema_sql new_db_is_wal_version_and_fk kill_mid_write_leaves_nothing
