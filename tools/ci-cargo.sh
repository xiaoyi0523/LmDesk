#!/usr/bin/env bash
# CI cargo 包装：失败时把 error/panic 摘要发成 GitHub 注解，
# 不登录也能从 check-runs annotations API 看到失败原因。
set +e
log="$(mktemp)"
cargo "$@" 2>&1 | tee "$log"
code=${PIPESTATUS[0]}
if [ "$code" -ne 0 ]; then
  grep -E "^(error(\[|:)|thread '.*' panicked|---- .* stdout ----|assertion|left:| right:|test result: FAILED)" -A 3 "$log" \
    | head -120 \
    | while IFS= read -r line; do
        esc=${line//%/%25}; esc=${esc//$'\r'/%0D}
        echo "::error file=tools/ci-cargo.sh,line=1::$esc"
      done
fi
exit "$code"
