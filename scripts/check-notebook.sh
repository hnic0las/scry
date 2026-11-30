#!/usr/bin/env bash
# Checks the notebooks Scry writes with Jupyter's own library: builds the
# sample merge (make-notebook-conflicts.sh), resolves the cells left in
# conflict each way with `git-scry resolve`, as `git mergetool` runs it,
# and has nbformat validate each file written.
#
#   pip install nbformat    (in a virtual environment, or the CI's Python)
#   cargo build -p git-scry
#   scripts/check-notebook.sh
#
# $PYTHON names the Python that has nbformat (python3 by default), and
# $GIT_SCRY the git-scry to check (target/debug/git-scry by default).
set -euo pipefail

workspace="$(cd "$(dirname "$0")/.." && pwd)"
python="${PYTHON:-python3}"
scry="${GIT_SCRY:-$workspace/target/debug/git-scry}"

"$python" -c 'import nbformat' 2> /dev/null || {
  echo "check-notebook: $python has no nbformat (pip install nbformat)" >&2
  exit 2
}
[ -x "$scry" ] || {
  echo "check-notebook: no $scry (cargo build -p git-scry)" >&2
  exit 2
}

"$workspace/scripts/make-notebook-conflicts.sh" > /dev/null
cd "$workspace/conflicts/notebook"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

file=analysis/visits.ipynb
versions="$(mktemp -d)"
trap 'rm -rf "$versions"' EXIT
git show ":1:$file" > "$versions/base.ipynb"
git show ":2:$file" > "$versions/ours.ipynb"
git show ":3:$file" > "$versions/theirs.ipynb"
cp "$file" "$versions/as-git-left"

for candidate in ours theirs ours-then-theirs theirs-then-ours base neither; do
  cp "$versions/as-git-left" "$file"
  "$scry" resolve --take "1=$candidate" --take "2=$candidate" --allow-invalid -- \
    "$versions/base.ipynb" "$versions/ours.ipynb" "$versions/theirs.ipynb" "$file" > /dev/null
  "$python" - "$file" "$candidate" <<'PYTHON'
import sys
import warnings

import nbformat

# nbformat repairs what it can and warns (a cell id used twice, a missing
# one): the file must be right as it is written, so a warning fails too.
warnings.simplefilter("error")
path, candidate = sys.argv[1:]
with open(path, encoding="utf-8") as file:
    notebook = nbformat.reads(file.read(), as_version=nbformat.NO_CONVERT)
nbformat.validate(notebook)
print(f"{candidate}: nbformat {notebook.nbformat}.{notebook.nbformat_minor}, {len(notebook.cells)} cells, valid")
PYTHON
done
cp "$versions/as-git-left" "$file"
