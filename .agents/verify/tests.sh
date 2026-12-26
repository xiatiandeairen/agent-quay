#!/bin/sh
# 约束点名的测试（av_ 开头）全跑一遍，把 cargo 的完整输出当结果记录。全部测试由 `just check` 跑。
cd "$(dirname "$0")/../.." || exit 2
out=$(mktemp -d "${TMPDIR:-/tmp}/aq-av-tests.XXXXXX")
cargo test --workspace --no-fail-fast -- av_ >"$out/tests.txt" 2>&1
code=$?
grep -E '^(error|warning: unused)|^test .* (FAILED|ignored)|panicked at|^test result: FAILED' "$out/tests.txt" | head -40
echo "record=$out/tests.txt format=cargo-text"
exit $code
