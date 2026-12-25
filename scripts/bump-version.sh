#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
VERSION_FILE="${ROOT_DIR}/VERSION"
VERSION_REGEX='^([0-9]+)\.([0-9])\.([0-9])(-fix([1-9][0-9]*))?$'

usage() {
  cat <<EOF
Usage: $(basename "$0") <command> [options]

Manage Weather Observatory versioning (ONLYOFFICE decimal-carry + -fixN suffix).

Commands:
  show                Print current version from VERSION.
  feature [--dry-run] Bump version by +0.0.1 (decimal carry) and clear any -fixN suffix.
  fix [--dry-run]     Append or increment -fixN suffix (e.g. 0.2.0 -> 0.2.0-fix1 -> 0.2.0-fix2).
  sync                Sync VERSION to package.json, src-tauri/Cargo.toml, and src-tauri/tauri.conf.json.
  --self-test         Verify all version transition rules without modifying files.
  -h, --help          Show this help message.
EOF
}

compute_next_version() {
  local current="$1"
  local mode="$2"

  if [[ ! "$current" =~ $VERSION_REGEX ]]; then
    echo "ERROR: Invalid version format '${current}' (expected X.Y.Z or X.Y.Z-fixN with single-digit Y,Z)" >&2
    return 1
  fi

  local major="${BASH_REMATCH[1]}"
  local minor="${BASH_REMATCH[2]}"
  local patch="${BASH_REMATCH[3]}"
  local fix_num="${BASH_REMATCH[5]:-}"

  case "$mode" in
    feature)
      local total=$(( 10#${major} * 100 + 10#${minor} * 10 + 10#${patch} + 1 ))
      local next_major=$(( total / 100 ))
      local next_minor=$(( (total / 10) % 10 ))
      local next_patch=$(( total % 10 ))
      echo "${next_major}.${next_minor}.${next_patch}"
      ;;
    fix)
      if [[ -z "$fix_num" ]]; then
        echo "${major}.${minor}.${patch}-fix1"
      else
        local next_fix=$(( 10#${fix_num} + 1 ))
        echo "${major}.${minor}.${patch}-fix${next_fix}"
      fi
      ;;
    *)
      echo "ERROR: Unknown bump mode '${mode}'" >&2
      return 1
      ;;
  esac
}

sync_manifests() {
  local version="$1"
  if [[ ! "$version" =~ $VERSION_REGEX ]]; then
    echo "ERROR: Invalid version format '${version}'" >&2
    exit 1
  fi
  node - "$ROOT_DIR" "$version" <<'NODE'
const fs = require("node:fs");
const path = require("node:path");

const [root, version] = process.argv.slice(2);

function replaceJsonVersion(relPath) {
  const file = path.join(root, relPath);
  if (!fs.existsSync(file)) return;
  const raw = fs.readFileSync(file, "utf8");
  const updated = raw.replace(/("version"\s*:\s*")[^"]*(")/, `$1${version}$2`);
  if (updated === raw && !raw.includes(`"version": "${version}"`)) {
    throw new Error(`Could not locate "version" field in ${relPath}`);
  }
  if (updated !== raw) fs.writeFileSync(file, updated);
  console.log(`SYNCED ${relPath} -> ${version}`);
}

function replaceCargoVersion(relPath) {
  const file = path.join(root, relPath);
  if (!fs.existsSync(file)) return;
  const raw = fs.readFileSync(file, "utf8");
  const updated = raw.replace(
    /(\[package\][\s\S]*?^version\s*=\s*")[^"]*(")/m,
    `$1${version}$2`,
  );
  if (updated === raw && !/^version\s*=\s*"/m.test(raw)) {
    throw new Error(`Could not locate [package].version in ${relPath}`);
  }
  if (updated !== raw) fs.writeFileSync(file, updated);
  console.log(`SYNCED ${relPath} -> ${version}`);
}

replaceJsonVersion("package.json");
replaceJsonVersion("src-tauri/tauri.conf.json");
replaceCargoVersion("src-tauri/Cargo.toml");
NODE
}

run_self_test() {
  local cases=(
    "0.0.1:feature:0.0.2"
    "0.0.9:feature:0.1.0"
    "0.9.9:feature:1.0.0"
    "0.0.1:fix:0.0.1-fix1"
    "0.0.1-fix1:fix:0.0.1-fix2"
    "0.0.1-fix2:feature:0.0.2"
    "0.0.2:fix:0.0.2-fix1"
    "1.9.9-fix3:feature:2.0.0"
  )

  local failures=0
  for entry in "${cases[@]}"; do
    IFS=':' read -r input mode expected <<< "$entry"
    actual="$(compute_next_version "$input" "$mode")"
    if [[ "$actual" != "$expected" ]]; then
      echo "FAIL: ${input} (${mode}) -> got '${actual}', expected '${expected}'" >&2
      failures=$((failures + 1))
    else
      echo "PASS: ${input} (${mode}) -> ${actual}"
    fi
  done

  if [[ "$failures" -gt 0 ]]; then
    echo "Self-test failed with ${failures} error(s)." >&2
    return 1
  fi
  echo "All ${#cases[@]} self-test cases passed."
}

read_current_version() {
  if [[ ! -f "$VERSION_FILE" ]]; then
    echo "ERROR: VERSION file not found at ${VERSION_FILE}" >&2
    exit 1
  fi
  tr -d '[:space:]' < "$VERSION_FILE"
}

if [[ $# -eq 0 ]]; then
  usage >&2
  exit 1
fi

COMMAND="$1"
shift

case "$COMMAND" in
  show)
    read_current_version
    echo ""
    ;;
  sync)
    sync_manifests "$(read_current_version)"
    ;;
  feature|fix)
    DRY_RUN=0
    while [[ $# -gt 0 ]]; do
      case "$1" in
        --dry-run)
          DRY_RUN=1
          ;;
        -h|--help)
          usage
          exit 0
          ;;
        *)
          echo "ERROR: Unknown option '$1'" >&2
          usage >&2
          exit 1
          ;;
      esac
      shift
    done
    current="$(read_current_version)"
    next="$(compute_next_version "$current" "$COMMAND")"
    if [[ "$DRY_RUN" -eq 1 ]]; then
      echo "[dry-run] ${current} -> ${next}"
    else
      printf '%s\n' "$next" > "$VERSION_FILE"
      sync_manifests "$next"
      echo "${current} -> ${next}"
    fi
    ;;
  --self-test)
    run_self_test
    ;;
  -h|--help)
    usage
    exit 0
    ;;
  *)
    echo "ERROR: Unknown command '${COMMAND}'" >&2
    usage >&2
    exit 1
    ;;
esac
