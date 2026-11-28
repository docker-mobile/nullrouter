#!/usr/bin/env bash
# One-shot developer-machine bootstrap: editors/language servers and local MCP
# servers used during NullRouter development. Safe to re-run.
set -euo pipefail

log() { printf '\033[1;36m[setup]\033[0m %s\n' "$*"; }

# Node provides npx for local MCP servers and npm-based language servers.
if ! command -v node >/dev/null 2>&1; then
    log "installing Node.js LTS"
    cd /tmp
    curl -fL --retry 3 -o node.tar.xz https://nodejs.org/dist/v26.13.1/node-v26.13.1-linux-x64.tar.xz
    mkdir -p /opt/node
    if command -v xz >/dev/null 2>&1; then
        tar -xJf node.tar.xz -C /opt/node --strip-components=1
    else
        # Minimal Ubuntu images often lack xz; lzma is in Python's stdlib.
        python3 -c 'import lzma,sys; open(sys.argv[2],"wb").write(lzma.open(sys.argv[1]).read())' node.tar.xz node.tar
        tar -xf node.tar -C /opt/node --strip-components=1
    fi
    for b in node npm npx corepack; do ln -sf "/opt/node/bin/$b" "/usr/local/bin/$b"; done
fi

log "installing npm language servers"
npm install -g --silent \
    typescript \
    typescript-language-server \
    vscode-langservers-extracted \
    yaml-language-server \
    @tailwindcss/language-server \
    bash-language-server
for b in /opt/node/bin/*language-server /opt/node/bin/tsc; do
    ln -sf "$b" "/usr/local/bin/$(basename "$b")"
done

if ! command -v uv >/dev/null 2>&1; then
    log "installing uv"
    curl -LsSf https://astral.sh/uv/install.sh | sh
fi
export PATH="$HOME/.local/bin:$PATH"

log "installing Python MCP servers"
for tool in mcp-server-git mcp-server-fetch mcp-server-time; do
    uv tool install --quiet "$tool" || uv tool upgrade --quiet "$tool" || true
done

if [[ "${SKIP_RUST_TOOLS:-0}" != "1" ]]; then
    log "installing Rust developer tools"
    . "$HOME/.cargo/env"
    for tool in cargo-watch cargo-expand cargo-nextest cargo-edit taplo-cli; do
        cargo install "$tool" --locked || true
    done
    # rust-src is large and not needed for building; rust-analyzer ships it if required.
    rustup component add rust-analyzer rustfmt clippy || true
fi

log "configuring local MCP servers"
set +e
opencode mcp add filesystem --global -- npx -y @modelcontextprotocol/server-filesystem /root/nullrouter 2>&1 | tail -3
opencode mcp add sequential-thinking --global -- npx -y @modelcontextprotocol/server-sequential-thinking 2>&1 | tail -3
opencode mcp add memory --global -- npx -y @modelcontextprotocol/server-memory 2>&1 | tail -3
opencode mcp add playwright --global -- npx -y @playwright/mcp@latest 2>&1 | tail -3
opencode mcp add git --global -- "$HOME/.local/bin/uvx" mcp-server-git --repository /root/nullrouter 2>&1 | tail -3
opencode mcp add fetch --global -- "$HOME/.local/bin/uvx" mcp-server-fetch 2>&1 | tail -3
opencode mcp add time --global -- "$HOME/.local/bin/uvx" mcp-server-time 2>&1 | tail -3
set -e

log "done — run: opencode mcp list"
