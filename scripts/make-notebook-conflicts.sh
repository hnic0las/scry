#!/usr/bin/env bash
# Builds conflicts/notebook: a merge stopped on a Jupyter notebook both
# branches ran and edited, to try the notebook merge by hand:
#
#   scripts/make-notebook-conflicts.sh      (make-conflicts.sh runs it too)
#   open the app on conflicts/notebook (Open Repository…, ⌘O)
#
# main and feature/weekly-trend both ran every cell again (other execution
# counts, other outputs, another Python version), each added cells, and
# both changed the title and the line that loads the data: git leaves
# markers all through the file; merged cell by cell, two cells are left.
#
# Like make-conflicts.sh, the repository ignores the rest of your git
# configuration (no signing, no hooks). It needs python3, to write the
# notebooks as Jupyter does.
set -euo pipefail

workspace="$(cd "$(dirname "$0")/.." && pwd)"
dir="$workspace/conflicts/notebook"

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME="Alex Martin" GIT_AUTHOR_EMAIL=alex@example.com
export GIT_COMMITTER_NAME="Alex Martin" GIT_COMMITTER_EMAIL=alex@example.com
export GIT_EDITOR=true

# Writes analysis/visits.ipynb as one side has it: base, main or feature.
notebook() {
  mkdir -p analysis
  python3 - "$1" <<'PYTHON'
import base64, json, sys

side = sys.argv[1]
ran = {"base": 0, "main": 10, "feature": 20}[side]


def code(id, number, source, output=""):
    outputs = [{"name": "stdout", "output_type": "stream", "text": [output + "\n"]}] if output else []
    return {"cell_type": "code", "execution_count": ran + number, "id": id, "metadata": {},
            "outputs": outputs, "source": source.splitlines(True)}


def markdown(id, source):
    return {"cell_type": "markdown", "id": id, "metadata": {}, "source": source.splitlines(True)}


title = {"base": "# Visits study", "main": "# Visits study, 2026", "feature": "# Visits and weekly trend"}[side]
load = {
    "base": 'df = pd.read_csv("data/visits.csv")',
    "main": 'df = pd.read_csv("data/visits.csv", sep=";")',
    "feature": 'df = pd.read_csv("data/visits_2026.csv", parse_dates=["day"])',
}[side]
plot = code("plot", 6, 'by_region.plot(kind="bar")\nplt.show()')
plot["outputs"] = [{
    "data": {"image/png": base64.b64encode((side * 600).encode()).decode(),
             "text/plain": ["<Figure size 640x480 with 1 Axes>"]},
    "metadata": {}, "output_type": "display_data",
}]
cells = [
    markdown("title", title + "\n\nVisits by region, from the daily export."),
    code("imports", 1, "import pandas as pd\nimport matplotlib.pyplot as plt"),
    code("load", 2, load + "\ndf.head()", side + ": 5 rows"),
    code("stats", 3, "df.describe()", side + ": count 365"),
    code("regions", 4, 'by_region = df.groupby("region")["visits"].sum()\nby_region', side + ": 4 regions"),
    plot,
]
if side == "main":
    cells.insert(2, code("options", 7, 'pd.set_option("display.max_rows", 50)'))
if side == "feature":
    cells.append(markdown("trend", "## Weekly trend"))
    cells.append(code("weekly", 8, 'df.set_index("day").resample("W")["visits"].sum().plot()'))
version = {"base": "3.11.4", "main": "3.12.1", "feature": "3.11.9"}[side]
notebook = {
    "cells": cells,
    "metadata": {
        "kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"},
        "language_info": {"name": "python", "version": version},
    },
    "nbformat": 4,
    "nbformat_minor": 5,
}
with open("analysis/visits.ipynb", "w") as file:
    file.write(json.dumps(notebook, sort_keys=True, indent=1, ensure_ascii=False) + "\n")
PYTHON
}

rm -rf "$dir"
mkdir -p "$dir" && cd "$dir"
git init --quiet --initial-branch=main
git config merge.conflictStyle zdiff3
printf '# Visits\n\nThe study is in analysis/visits.ipynb.\n' > README.md
notebook base
git add . && git commit --quiet -m "Study visits by region"

git switch --quiet -c feature/weekly-trend
notebook feature
git commit --quiet -am "Add the weekly trend, from the 2026 export"

git switch --quiet main
notebook main
git commit --quiet -am "Read the export with its separator, show more rows"

git merge feature/weekly-trend > /dev/null 2>&1 || true

echo "A merge stopped on a notebook: conflicts/notebook"
