#!/bin/sh
# 约束 contract/english-output：跑输出语言的验收测试（帮助和出错提示、完整生命周期的日志、用户文字原样回显）。
# 退出码：0 过；1 拦（任一点名测试失败、被忽略或没执行）；2 检查出错（编译不过）。判定见 ../../../lib/named-tests.sh。
exec sh "$(dirname "$0")/../../../lib/named-tests.sh" contract/english-output --test acceptance -- \
  lang::help_usage_and_config_errors_are_english lang::log_of_a_full_lifecycle_is_english lang::user_text_is_echoed_as_is
