#!/bin/sh

set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/../.." && pwd)
INSTALLER="$REPO_ROOT/werkzeug/install.sh"
UNINSTALLER="$REPO_ROOT/werkzeug/uninstall.sh"
SHELL_BIN=${INSTALL_SHELL:-sh}
TMP_ROOT=$(mktemp -d "${TMPDIR:-/tmp}/orchester-install-root-test.XXXXXX")
TAB=$(printf '\t')

cleanup() {
  if [ -n "${TMP_ROOT:-}" ] && [ -d "$TMP_ROOT" ]; then
    rm -rf -- "$TMP_ROOT"
  fi
}
trap cleanup EXIT HUP INT TERM

fail() {
  printf '%s\n' "install root test: $*" >&2
  exit 1
}

FAKE_REPO="$TMP_ROOT/repo"
mkdir -p "$FAKE_REPO/werkzeug" "$FAKE_REPO/kisten/konsole"
cp "$INSTALLER" "$FAKE_REPO/werkzeug/install.sh"
: > "$FAKE_REPO/Cargo.toml"

FAKE_BIN="$TMP_ROOT/fake-bin"
mkdir -p "$FAKE_BIN"

cat > "$FAKE_BIN/cargo" <<'EOF'
#!/bin/sh
root=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --root)
      root=$2
      shift 2
      ;;
    *)
      shift
      ;;
  esac
done
[ -n "$root" ] || exit 9
mkdir -p "$root/bin"
if [ "${FAKE_CARGO_VERSION_FAIL:-0}" = "1" ]; then
  printf '%s\n' '#!/bin/sh' 'exit 1' > "$root/bin/orchester"
else
  printf '%s\n' '#!/bin/sh' 'printf "%s\n" "orchester test 0.0.0"' 'exit 0' > "$root/bin/orchester"
fi
chmod +x "$root/bin/orchester"
EOF
for name in git curl cc gcc; do
  printf '%s\n' '#!/bin/sh' 'exit 1' > "$FAKE_BIN/$name"
done
printf '%s\n' '#!/bin/sh' 'printf "%s\n" "host: x86_64-unknown-linux-gnu"' > "$FAKE_BIN/rustc"
chmod +x "$FAKE_BIN/cargo" "$FAKE_BIN/git" "$FAKE_BIN/curl" "$FAKE_BIN/cc" "$FAKE_BIN/gcc" "$FAKE_BIN/rustc"
TEST_PATH="$FAKE_BIN:/usr/bin:/bin"

REAL_PARENT="$TMP_ROOT/real-parent"
ALIAS_PARENT="$TMP_ROOT/alias-parent"
mkdir -p "$REAL_PARENT"
if ! ln -s "$REAL_PARENT" "$ALIAS_PARENT" 2>/dev/null || [ ! -L "$ALIAS_PARENT" ]; then
  printf '%s\n' 'install root test: SKIP symlinked install root (host denied symlink creation)'
  exit 0
fi

TEST_HOME="$TMP_ROOT/home"
mkdir -p "$TEST_HOME"
printf '%s\n' '# keep me' > "$TEST_HOME/.profile"
ROOT_LOGICAL="$ALIAS_PARENT/install-root"
ROOT_PHYSICAL="$REAL_PARENT/install-root"
RECEIPT="$ROOT_PHYSICAL/.orchester/install.receipt"

HOME="$TEST_HOME" PATH="$TEST_PATH" "$SHELL_BIN" "$FAKE_REPO/werkzeug/install.sh" \
  --root "$ROOT_LOGICAL" >/dev/null 2>&1 \
  || fail 'installer failed with a symlinked root parent'
[ -f "$RECEIPT" ] || fail 'installer did not write a receipt at the physical root'
grep -F "install_root$TAB$ROOT_PHYSICAL" "$RECEIPT" >/dev/null 2>&1 \
  || fail 'receipt did not record the physical install root'
grep -F "bin$TAB$ROOT_PHYSICAL/bin/orchester" "$RECEIPT" >/dev/null 2>&1 \
  || fail 'receipt did not record the physical binary path'
if grep -F "$ALIAS_PARENT" "$RECEIPT" >/dev/null 2>&1; then
  fail 'receipt recorded a logical path through the symlinked parent'
fi
grep -F "export PATH=\"$ROOT_PHYSICAL/bin:\$PATH\"" "$TEST_HOME/.profile" >/dev/null 2>&1 \
  || fail 'profile did not receive the physical PATH line'
grep -F "path_line$TAB" "$RECEIPT" >/dev/null 2>&1 \
  || fail 'receipt did not record the profile update'

HOME="$TEST_HOME" PATH="$TEST_PATH" "$SHELL_BIN" "$UNINSTALLER" \
  --root "$ROOT_LOGICAL" >/dev/null 2>&1 \
  || fail 'uninstaller failed for a symlinked root parent'
[ ! -e "$ROOT_PHYSICAL/bin/orchester" ] || fail 'uninstaller left the binary behind'
[ ! -e "$RECEIPT" ] || fail 'uninstaller left the receipt behind'
if grep -F "export PATH=\"$ROOT_PHYSICAL/bin:\$PATH\"" "$TEST_HOME/.profile" >/dev/null 2>&1; then
  fail 'uninstaller left the profile PATH line behind'
fi

# A failed version check must leave an uninstallable receipt and leave profiles
# untouched because no environment modifications happen before the check.
FAIL_HOME="$TMP_ROOT/fail-home"
mkdir -p "$FAIL_HOME"
printf '%s\n' '# keep me' > "$FAIL_HOME/.profile"
FAIL_ROOT="$TMP_ROOT/version-fail-root"
if HOME="$FAIL_HOME" PATH="$TEST_PATH" FAKE_CARGO_VERSION_FAIL=1 \
  "$SHELL_BIN" "$FAKE_REPO/werkzeug/install.sh" --root "$FAIL_ROOT" >/dev/null 2>&1; then
  fail 'installer accepted a failing version check'
fi
[ -f "$FAIL_ROOT/.orchester/install.receipt" ] || fail 'version failure left no receipt'
if grep -F '# Orchester CLI' "$FAIL_HOME/.profile" >/dev/null 2>&1; then
  fail 'version failure modified the shell profile before checking'
fi
HOME="$FAIL_HOME" PATH="$TEST_PATH" "$SHELL_BIN" "$UNINSTALLER" \
  --root "$FAIL_ROOT" --no-path-update >/dev/null 2>&1 \
  || fail 'receipt after version failure was not uninstallable'

# A failure during a later profile update rolls back earlier profile changes.
ROLLBACK_HOME="$TMP_ROOT/rollback-home"
mkdir -p "$ROLLBACK_HOME"
printf '%s\n' '# keep profile' > "$ROLLBACK_HOME/.profile"
printf '%s\n' '# keep bashrc' > "$ROLLBACK_HOME/.bashrc"
chmod 400 "$ROLLBACK_HOME/.bashrc"
if (printf '' >> "$ROLLBACK_HOME/.bashrc") 2>/dev/null; then
  printf '%s\n' 'install root test: SKIP profile rollback (read-only profile remained writable)'
else
  ROLLBACK_ROOT="$TMP_ROOT/rollback-root"
  if HOME="$ROLLBACK_HOME" PATH="$TEST_PATH" "$SHELL_BIN" "$FAKE_REPO/werkzeug/install.sh" \
    --root "$ROLLBACK_ROOT" >/dev/null 2>&1; then
    fail 'installer ignored an unwritable shell profile'
  fi
  if grep -F '# Orchester CLI' "$ROLLBACK_HOME/.profile" >/dev/null 2>&1; then
    fail 'failed install left the rollback profile line behind'
  fi
  grep -F '# keep profile' "$ROLLBACK_HOME/.profile" >/dev/null 2>&1 \
    || fail 'failed install damaged the existing profile'
  [ -f "$ROLLBACK_ROOT/.orchester/install.receipt" ] \
    || fail 'rolled-back install left no base receipt'
  HOME="$ROLLBACK_HOME" PATH="$TEST_PATH" "$SHELL_BIN" "$UNINSTALLER" \
    --root "$ROLLBACK_ROOT" --no-path-update >/dev/null 2>&1 \
    || fail 'rolled-back installation was not uninstallable'
fi

printf '%s\n' 'install root tests passed'
