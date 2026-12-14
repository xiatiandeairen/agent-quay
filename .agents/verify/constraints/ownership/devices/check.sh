#!/bin/sh
# 规则 ownership/devices：跑设备归属的单元测试（设备名归谁、别的账本的设备何时可收）和验收测试（两个账本互不删、
# 默认账本按闲置和主人信息收别的账本的、用户自己的设备不动、Android 的 AVD 跟着实例走）。
# 退出码：0 过；1 拦（任一点名测试失败、被忽略或没执行）；2 检查出错（编译不过）。两组都跑，2 优先于 1。
lib="$(dirname "$0")/../../../lib/named-tests.sh"
sh "$lib" ownership/devices -p aq-core --lib -- \
  devname::tests::tagged_names_belong_only_to_their_ledger devname::tests::legacy_names_only_for_default_ledger \
  devname::tests::unknown_names_are_never_mine devname::tests::other_ledger_names_are_recognized_strictly \
  devname::tests::foreign_device_deleted_only_after_continuous_idle devname::tests::foreign_device_reclaimed_when_holder_gone_or_expired; a=$?
sh "$lib" ownership/devices --test acceptance -- \
  ledgers::two_ledgers_never_delete_each_others_devices ledgers::legacy_names_reclaimed_only_by_default_ledger \
  ledgers::default_ledger_deletes_other_ledgers_idle_simulators_only ledgers::non_default_ledgers_never_delete_other_ledgers_simulators \
  ledgers::default_ledger_reclaims_other_ledgers_devices_when_holder_exits ledgers::default_ledger_reclaims_other_ledgers_devices_after_hold_time \
  ledgers::non_default_ledgers_never_reclaim_by_owner android::reconcile_kills_only_aq_orphans_never_user_emulator \
  spec::android_avd_goes_with_the_instance_and_leftovers_are_swept; b=$?
for r in $a $b; do [ "$r" -eq 2 ] && exit 2; done
[ "$a" -eq 0 ] && [ "$b" -eq 0 ] && exit 0
exit 1
