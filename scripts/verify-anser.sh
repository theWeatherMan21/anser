# 雁信 Anser · 一条命令复跑（分页 / 同步 / 预览 / 体验逻辑 / 构建）
#
# 判据：所有自动套件必须 0 新增失败；完整 lib 与前端套件允许「已登记基线失败」，
# 但必须与本目录下 known-*.txt 逐项一致。真实 WKWebView 界面绘制不在本脚本能力内，
# 一律输出 ui_render=blocked，绝不以 jsdom / SQL / first-refresh 冒充真机证据。
#
# 用法：
#   scripts/verify-anser.sh                  # 自动项全跑；UI 渲染 blocked → 退出 2
#   scripts/verify-anser.sh --automated-only # 只按自动项判定；全绿退出 0
#   scripts/verify-anser.sh --skip-full      # 跳过完整 lib（约 2.5 分钟）
#   scripts/verify-anser.sh --build          # 自动项通过后构建一次（pnpm build）
#   scripts/verify-anser.sh --data           # 额外只读统计真实库范围（immutable=1，约 20s）
#
# 环境变量：
#   ANSER_VERIFY_DIR     日志目录（默认 ~/.hermes/cache/scratch/anser-verify/<时间戳>）
#   ANSER_VERIFY_TARGET  CARGO_TARGET_DIR（默认 ~/.hermes/cache/scratch/anser-target-verify）
#   ANSER_DB             真实库路径（--data 用，默认用户 Application Support 下的 mail.sqlite3）
#
# 退出码：0 = 自动项全绿；1 = 自动项有红/新增失败；2 = 自动项全绿但真实 UI 渲染未验证（blocked）。

set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STAMP="$(date +%Y%m%d-%H%M%S)"
RUN_DIR="${ANSER_VERIFY_DIR:-$HOME/.hermes/cache/scratch/anser-verify/$STAMP}"
TARGET_DIR="${ANSER_VERIFY_TARGET:-$HOME/.hermes/cache/scratch/anser-target-verify}"
KNOWN_LIB="$ROOT/scripts/verify/known-lib-failures.txt"
KNOWN_FRONTEND="$ROOT/scripts/verify/known-frontend-failing-files.txt"
MANIFEST="$RUN_DIR/summary.txt"

AUTOMATED_ONLY=0
SKIP_FULL=0
DO_BUILD=0
DO_DATA=0
for arg in "$@"; do
  case "$arg" in
    --automated-only) AUTOMATED_ONLY=1 ;;
    --skip-full) SKIP_FULL=1 ;;
    --build) DO_BUILD=1 ;;
    --data) DO_DATA=1 ;;
    *) echo "unknown argument: $arg" >&2; exit 64 ;;
  esac
done

mkdir -p "$RUN_DIR"
: > "$MANIFEST"
export CARGO_TARGET_DIR="$TARGET_DIR"

FAILED=0
record() { printf '%s\n' "$*" | tee -a "$MANIFEST"; }

step_result() {
  local name="$1" rc="$2" note="${3:-}"
  printf '%s=%s\n' "$name" "$rc" >> "$RUN_DIR/exit-codes.txt"
  if [ "$rc" -eq 0 ]; then
    record "[verify] $name exit=0 pass ${note}"
  else
    record "[verify] $name exit=$rc FAIL ${note}"
    FAILED=1
  fi
}

# 跑一步，只写日志；判定与记分由调用方决定。
run_only() {
  local name="$1"; shift
  local log="$RUN_DIR/$name.log"
  echo "[verify] $name running -> $log"
  "$@" >"$log" 2>&1
  return $?
}

# 跑一步并按退出码记分。
run_step() {
  local name="$1"; shift
  run_only "$name" "$@"
  local rc=$?
  step_result "$name" "$rc"
  return $rc
}

cargo_test() {
  cargo test --manifest-path src-tauri/Cargo.toml --lib "$@"
}

# 从 lib 汇总里提取最终失败集合（最后一个 failures: 段）。
lib_failure_set() {
  local log="$1" start
  start="$(grep -an '^failures:$' "$log" | tail -1 | cut -d: -f1)"
  if [ -z "$start" ]; then
    : > "$RUN_DIR/lib-failures-actual.txt"
    return
  fi
  sed -n "${start},\$p" "$log" \
    | grep -E '^    [a-zA-Z0-9_:]+$' \
    | sed 's/^ *//' | LC_ALL=C sort -u > "$RUN_DIR/lib-failures-actual.txt"
}

record "雁信一条命令复跑 · $(date '+%Y-%m-%d %H:%M:%S %z')"
record "repo=$ROOT head=$(git -C "$ROOT" rev-parse --short HEAD) branch=$(git -C "$ROOT" branch --show-current)"
record "run_dir=$RUN_DIR"
record "cargo_target_dir=$CARGO_TARGET_DIR"
record "engine=rust lib tests + vitest/jsdom（非 WKWebView 渲染）"

cd "$ROOT" || exit 1

# 1. 分页：真实 mail_page 逐页 vs 独立全集投影。
if run_step paging cargo_test paging::tests -- --test-threads=1; then
  grep -a "test result" "$RUN_DIR/paging.log" | tail -1 >> "$MANIFEST"
fi

# 2. 全量同步：按账号 × 文件夹对照服务端/本地 UID 集合。
if run_step sync cargo_test sync_uid_fixture -- --test-threads=1 --nocapture; then
  grep -a "test result" "$RUN_DIR/sync.log" | tail -1 >> "$MANIFEST"
fi

# 3. 预览：新邮件、历史空预览、退避、多 charset、同步并发。
if run_step preview cargo_test preview_fixture -- --test-threads=1 --nocapture; then
  grep -a "test result" "$RUN_DIR/preview.log" | tail -1 >> "$MANIFEST"
fi
if run_step preview_backoff cargo_test preview_backoff -- --test-threads=1 --nocapture; then
  grep -a "test result" "$RUN_DIR/preview_backoff.log" | tail -1 >> "$MANIFEST"
fi

# 4. 同步网络套件：修复项所在模块的定向回归。
if run_step network cargo_test network::tests -- --test-threads=1; then
  grep -a "test result" "$RUN_DIR/network.log" | tail -1 >> "$MANIFEST"
fi

# 5. 完整 lib：允许已登记的 13 项既有失败，但不允许新增失败。
if [ "$SKIP_FULL" -eq 0 ]; then
  run_only lib_full cargo_test -- --test-threads=1
  rc=$?
  if [ "$rc" -eq 0 ]; then
    step_result lib_full 0
  else
    lib_failure_set "$RUN_DIR/lib_full.log"
    if [ ! -f "$KNOWN_LIB" ]; then
      record "[verify] lib_full FAIL 缺少基线清单 $KNOWN_LIB"
      FAILED=1
    else
      LC_ALL=C comm -13 "$KNOWN_LIB" "$RUN_DIR/lib-failures-actual.txt" > "$RUN_DIR/lib-failures-new.txt"
      LC_ALL=C comm -23 "$KNOWN_LIB" "$RUN_DIR/lib-failures-actual.txt" > "$RUN_DIR/lib-failures-gone.txt"
      new_count=$(wc -l < "$RUN_DIR/lib-failures-new.txt" | tr -d ' ')
      gone_count=$(wc -l < "$RUN_DIR/lib-failures-gone.txt" | tr -d ' ')
      if [ "$new_count" = "0" ]; then
        step_result lib_full 0 "raw_exit=$rc known_failures=$(wc -l < "$KNOWN_LIB" | tr -d ' ') new=0 baseline_now_green=$gone_count"
        grep -a "test result" "$RUN_DIR/lib_full.log" | tail -1 >> "$MANIFEST"
      else
        step_result lib_full 1 "new_failures=$new_count"
        cat "$RUN_DIR/lib-failures-new.txt" >> "$MANIFEST"
      fi
    fi
  fi
else
  record "[verify] lib_full skipped"
fi

# 6. 前端：jsdom 逻辑回归（不是 WKWebView 帧证据）。允许登记在案的失败文件。
run_only frontend pnpm test:ci
rc=$?
if [ "$rc" -eq 0 ]; then
  step_result frontend 0
  grep -aE "Test Files|Tests  " "$RUN_DIR/frontend.log" | tail -2 >> "$MANIFEST"
else
  grep -a '^ FAIL  src/' "$RUN_DIR/frontend.log" | sed 's/^ FAIL  //' | cut -d' ' -f1 | LC_ALL=C sort -u > "$RUN_DIR/frontend-failing-files.txt"
  if [ -f "$KNOWN_FRONTEND" ]; then
    LC_ALL=C comm -13 "$KNOWN_FRONTEND" "$RUN_DIR/frontend-failing-files.txt" > "$RUN_DIR/frontend-failing-new.txt"
    new_count=$(wc -l < "$RUN_DIR/frontend-failing-new.txt" | tr -d ' ')
    if [ "$new_count" = "0" ]; then
      step_result frontend 0 "raw_exit=$rc known_failing_files=$(wc -l < "$KNOWN_FRONTEND" | tr -d ' ') new=0"
      grep -aE "Test Files|Tests  " "$RUN_DIR/frontend.log" | tail -2 >> "$MANIFEST"
    else
      step_result frontend 1 "new_failing_files=$new_count"
      cat "$RUN_DIR/frontend-failing-new.txt" >> "$MANIFEST"
    fi
  else
    record "[verify] frontend FAIL 缺少基线清单 $KNOWN_FRONTEND"
    FAILED=1
  fi
fi

# 7. 体验渲染：本机无 headless 生产 WKWebView 通道；严格静默隔离下不启动桌面实例。
record "[verify] ui_render=blocked reason=no-headless-production-wkwebview 未启动/操作桌面实例；jsdom 与 SQL 不能冒充真实绘制"
record "[verify] ui_render_scenarios=startup-list,search,folder-switch,three-conversations,r22-5-frames 未执行"

# 8. 真实库只读范围（可选）。
if [ "$DO_DATA" -eq 1 ]; then
  DB="${ANSER_DB:-$HOME/Library/Application Support/dev.maildesk.desktop/mail.sqlite3}"
  if [ -f "$DB" ]; then
    URI="file:${DB}?immutable=1"
    {
      echo "db=$DB mode=immutable"
      printf 'messages='; sqlite3 "$URI" "select count(*) from messages;"
      printf 'sources_active='; sqlite3 "$URI" "select count(*) from sources where active=1;"
      printf 'empty_preview='; sqlite3 "$URI" "select count(*) from messages where coalesce(json_extract(data,'\$.preview'),'')='';"
    } > "$RUN_DIR/real-data.txt" 2>&1
    record "[verify] real_data=see $RUN_DIR/real-data.txt"
  else
    record "[verify] real_data=missing db=$DB"
  fi
else
  record "[verify] real_data=skipped（--data 打开；只读 immutable=1）"
fi

# 9. 构建：只在自动项全绿时构建一次。
if [ "$DO_BUILD" -eq 1 ]; then
  if [ "$FAILED" -eq 0 ]; then
    if run_step build pnpm build; then
      grep -a "built in" "$RUN_DIR/build.log" | tail -1 >> "$MANIFEST"
    fi
  else
    record "[verify] build=skipped（自动项未全绿，不构建）"
  fi
else
  record "[verify] build=skipped（--build 打开；通过后只构建一次）"
fi

if [ "$FAILED" -ne 0 ]; then
  record "[verify] result=FAIL"
  exit 1
fi
if [ "$AUTOMATED_ONLY" -eq 1 ]; then
  record "[verify] result=PASS（automated-only；真实 UI 渲染仍为 blocked）"
  exit 0
fi
record "[verify] result=INCOMPLETE（自动项全绿，真实 UI 渲染 blocked）"
exit 2
