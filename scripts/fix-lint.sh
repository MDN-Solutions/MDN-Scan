#!/usr/bin/env bash
# Fixes what the CI linters can fix by themselves (C++, Rust, Python and
# GDScript formatting), then reports what is left. Run it before pushing:
#
#   scripts/fix-lint.sh
#
# Install the same tool versions as CI first (formatting changes between
# clang-format versions):
#
#   pip install --require-hashes --no-deps -r .github/requirements/ci-tools.txt
#
# A tool that is not installed is skipped with a warning. clang-tidy is not run
# here because it needs a build: see "Local usage" in docs/PIPELINE.md.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

# Same directories as CPP_DIRS in .github/workflows/ci.yml.
cpp_dirs=(core app ext-diag bridge-j2534)
cpp_exts=(c cc cpp cxx h hh hpp hxx inl ipp)
status=0

have() { command -v "$1" >/dev/null 2>&1; }
skip() { echo "skip: $1 is not installed" >&2; }

# --- C++ ---------------------------------------------------------------------
if have clang-format; then
  want=$(grep -oE '^clang-format==[0-9]+' .github/requirements/ci-tools.in | cut -d= -f3)
  got=$(clang-format --version | grep -oE 'version [0-9]+' | cut -d' ' -f2)
  if [[ "${got}" != "${want}" ]]; then
    echo "warning: clang-format ${got} is installed, CI uses ${want}; the result may differ" >&2
  fi
  specs=()
  for dir in "${cpp_dirs[@]}"; do
    for ext in "${cpp_exts[@]}"; do specs+=("${dir}/*.${ext}"); done
  done
  files=()
  while IFS= read -r -d '' file; do files+=("${file}"); done < <(git ls-files -z -- "${specs[@]}")
  if ((${#files[@]})); then
    echo "clang-format: ${#files[@]} files"
    clang-format -i "${files[@]}"
  fi
else
  skip clang-format
fi

# --- Rust --------------------------------------------------------------------
if have cargo; then
  echo "cargo fmt"
  cargo fmt --all
else
  skip cargo
fi

# --- Python ------------------------------------------------------------------
if have ruff; then
  echo "ruff"
  ruff check --fix --quiet tools scripts || status=1
  ruff format --quiet tools scripts
else
  skip ruff
fi

# --- GDScript ----------------------------------------------------------------
if have gdformat; then
  echo "gdformat / gdlint"
  gdformat godot
  gdlint godot || status=1
else
  skip gdformat
fi

# --- Spelling (report only: -w would "fix" Portuguese words) ----------------
if have typos; then
  echo "typos"
  typos --format brief || status=1
else
  skip typos
fi

if ((status)); then
  echo "Some problems need a manual fix (see above)." >&2
else
  echo "Done. Review the changes with: git diff"
fi
exit "${status}"
