#!/usr/bin/env bash
# Set up Graphify (https://github.com/Graphify-Labs/graphify) for this repo:
# a local knowledge graph of the code that Claude Code queries instead of grepping.
# Code is parsed locally with tree-sitter; with GRAPHIFY_BACKEND=none nothing is sent to any LLM.
set -euo pipefail
cd "$(dirname "$0")/.."

# 1. uv (Graphify's recommended installer). Installs to ~/.local/bin.
if ! command -v uv >/dev/null 2>&1; then
  echo "==> installing uv"
  curl -LsSf https://astral.sh/uv/install.sh | sh
  export PATH="$HOME/.local/bin:$PATH"
fi

# 2. The CLI. The official PyPI package is "graphifyy" (double y); the command is "graphify".
echo "==> installing graphify"
uv tool install graphifyy || uv tool upgrade graphifyy
export PATH="$HOME/.local/bin:$PATH"

# 3. Register the /graphify skill and query-first hooks for Claude Code in this repo only
#    (writes under .claude/; commit those files if you want them shared).
echo "==> registering Claude Code skill for this project"
graphify install --project

# 4. Build the graph: code only, fully offline. Output goes to graphify-out/.
echo "==> building the code graph"
GRAPHIFY_BACKEND=none graphify extract . --code-only

# 5. Rebuild the graph automatically on commit and branch checkout.
echo "==> installing git hooks"
graphify hook install

echo
echo "Done. Open graphify-out/graph.html in a browser, read graphify-out/GRAPH_REPORT.md,"
echo "or try:  graphify explain \"spawn_and_boot\"   /   graphify path \"deploy\" \"spawn_and_boot\""
