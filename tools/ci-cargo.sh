#!/usr/bin/env bash
# CI cargo 包装：失败时把关键行发成 GitHub 注解（上限约 10 条，
# 只发最关键的），不登录也能从 check-runs annotations API 看失败原因。
set +e
log="$(mktemp)"
cargo --color=never "$@" 2>&1 | tee "$log"
code=${PIPESTATUS[0]}
if [ "$code" -ne 0 ]; then
  grep -E "^(error(\[|:)|thread '.*' panicked|---- .* stdout ----|assertion|left:| right:|test result: FAILED|error: test failed|error: could not compile)" -A 2 "$log" \
    | grep -vE '^--$' | head -9 \
    | while IFS= read -r line; do
        esc=${line//%/%25}; esc=${esc//$'\r'/%0D}
        echo "::error file=tools/ci-cargo.sh,line=1::$esc"
      done
fi
exit "$code"
