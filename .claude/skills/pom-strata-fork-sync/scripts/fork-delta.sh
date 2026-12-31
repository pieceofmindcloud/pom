#!/usr/bin/env bash
# What an upstream Strata range brings, seen from the POM fork. Read-only.
#
#   fork-delta.sh [NEW_UPSTREAM] [POM_REF]      (defaults: upstream/main, pom/pom)
#
# Run in a Strata checkout after `git fetch upstream && git fetch pom`.
set -euo pipefail
export LC_ALL=C          # git's messages are translated otherwise, and the conflict lines below are matched in English

new=${1:-upstream/main}
pom=${2:-pom/pom}
old=$(git merge-base "$pom" "$new")
gen=engine/src/program/generate.cpp
section() { printf '\n## %s\n' "$1"; }
added() { comm -13 <("$1" "$old") <("$1" "$new"); }
removed() { comm -23 <("$1" "$old") <("$1" "$new"); }

echo "# Upstream delta for the POM's Strata fork"
echo "merge base:   $(git log -1 --format='%h %ad %s' --date=short "$old")"
echo "new upstream: $(git log -1 --format='%h %ad %s' --date=short "$new") ($(git describe --tags --exact-match "$new" 2>/dev/null || echo 'no tag: prefer a release tag'))"
echo "pom:          $(git log -1 --format='%h %ad %s' --date=short "$pom")"
echo "pom / upstream only commits: $(git rev-list --left-right --count "$pom...$new")"

section "Textual conflicts (git merge-tree)"
git merge-tree --write-tree --name-only "$pom" "$new" 2>/dev/null | sed -n 's/^CONFLICT ([^)]*): //p' || true

section "Hot files: changed on both sides (read every one, conflict or not)"
pom_files=$(git diff --name-only "$old" "$pom" | sort)
comm -12 <(echo "$pom_files") <(git diff --name-only "$old" "$new" | sort)

section "Line endings that changed (a whole-file conflict: normalise, merge, write back)"
while read -r f; do
  a=$(git show "$old:$f" 2>/dev/null | grep -c $'\r' || true); b=$(git show "$new:$f" 2>/dev/null | grep -c $'\r' || true)
  { [[ "$a" == 0 && "$b" != 0 ]] || [[ "$a" != 0 && "$b" == 0 ]]; } && echo "$f: CR lines $a -> $b"
done <<<"$pom_files" || true

flags() { git show "$1:$gen" | grep -oE 'a == "--[a-z0-9-]+"' | grep -oE -- '--[a-z0-9-]+' | sort -u; }
section "Engine flags ($gen)"
added flags | sed 's/^/+ /'; removed flags | sed 's/^/- /'

editable() { git show "$1:terminal/serve/runconfig.py" | grep -oE '^    \("[a-z0-9_.]+"' | tr -d ' ("' | sort -u; }
section "Editable settings (terminal/serve/runconfig.py: what pom_settings may carry)"
added editable | sed 's/^/+ /'; removed editable | sed 's/^/- /'

cfg() { git show "$1:terminal/serve/server.py" | grep -oE 'cfg(\.get\(|\[)"[a-z0-9_.]+"' | grep -oE '"[^"]+"' | sort -u; }
section "Server config keys (terminal/serve/server.py)"
added cfg | sed 's/^/+ /'; removed cfg | sed 's/^/- /'

envs() { git grep -hoE '"STRATA_[A-Z0-9_]+"' "$1" -- engine/src/program engine/src/core engine/src/prefill terminal/serve | sort -u; }
section "Environment variables (count, then the list)"
added envs | wc -l; added envs | tr '\n' ' '; echo

targets() { git grep -hoE 'add_executable\(strata[a-z0-9_-]*' "$1" -- engine | sort -u; }
section "Engine programs"
added targets | sed 's/^/+ /'; removed targets | sed 's/^/- /'

section "Build inputs of the plugin"
git diff --stat "$old" "$new" -- terminal/requirements.txt tools/packaging/mac/build_engine.sh engine/metal/src/resource_path.h | cat
echo "llama.cpp pin: $(git show "$old:terminal/setup.py" | grep -oE '[0-9a-f]{40}' | head -1) -> $(git show "$new:terminal/setup.py" | grep -oE '[0-9a-f]{40}' | head -1)"
