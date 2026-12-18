# <img src="public/images/logo.png" alt="Clawnetes Logo" width="48" height="48" align="center" style="margin-right: 8px;"> Clawnetes

**The Native Desktop Control Plane for OpenClaw, Hermes Agent, and n8n Nod.**

Forget wrestling with shell scripts, Docker sockets, SSH tunnels, and config schemas. Clawnetes installs, configures, monitors, and chats with your AI agents locally or on remote Linux servers in minutes.

If you'd like to help us achieve the dream of an AI-first company driven by a fleet of AI agents powered by OpenClaw, Hermes Agent, and n8n Nod, consider supporting Clawnetes's development. Thank you!

[Donate to help Clawnetes' development](https://buy.stripe.com/bJe3cwdjT4cyeDZdCS7wA00)

## Supported Agent Platforms

Clawnetes manages all three runtimes side-by-side across both **Local** and **Remote SSH** environments:

- **OpenClaw (`2026.12+`)** — Native `agents.entries` & `modelPolicy` config schema, Node.js 24/26 prerequisite management, Protocol v4 WebSocket live streaming, workspace markdown editing (`IDENTITY.md`, `USER.md`, `SOUL.md`), multi-agent routing, sandbox/tool policies, Telegram & WhatsApp channels, and one-click auto-authenticated Control UI launch.
- **Hermes Agent (`v1.0.x`)** — Managed Python runtime, YAML/`config.yaml` & `.env` editing, OpenAI-compatible API server with streaming runs, terminal backend & reasoning effort controls, and remote SSH tunneling.
- **n8n Nod** — Self-hosted Docker stack (`compose.yaml` + `.env`) with automatic Docker Engine, Colima, OrbStack, Rancher Desktop, Docker Compose v2–v5, Buildx, and VM memory checks, one-click auto-authenticated Web UI launch, and live bidirectional conversation sync with the Nod Web UI.

## Download & Install

### macOS
1. Download the latest **`Clawnetes_<version>_aarch64.dmg`** from the [Releases Page](https://github.com/clawnetes/Clawnetes/releases).
2. Open the `.dmg` and drag **Clawnetes** to your `Applications` folder.
3. **Important:** macOS Gatekeeper may flag unsigned builds on first launch. Run this once in Terminal:
   ```bash
   xattr -dr com.apple.quarantine /Applications/Clawnetes.app
   ```
4. Launch **Clawnetes**, pick **OpenClaw**, **Hermes Agent**, or **n8n Nod**, and follow the 4-stage Setup Studio (`Target` → `Preflight` → `Configure` → `Deploy`).

### Windows
1. Download the latest **`Clawnetes_<version>_x64_en-US.msi`** installer from the [Releases Page](https://github.com/clawnetes/Clawnetes/releases).
2. Run the installer and launch **Clawnetes**. *(OpenClaw and Hermes Agent on Windows use a WSL2-managed workflow; n8n Nod uses Docker Desktop / WSL2 Docker).*

### Linux (Remote SSH)
Native Linux desktop packages are not published yet, but you can provision and operate any remote Linux server directly from macOS or Windows:
1. Open **Setup Studio** and select **Remote SSH**.
2. Enter your server IP/hostname, SSH user, and private key (or password) and test the connection.
3. Clawnetes handles dependency setup, native SFTP `0600` config deployment, service startup, and encrypted SSH port forwarding (`127.0.0.1:28789`) automatically.

## Key Features

### Control Plane & UX
- **Operate-Mode Workspace:** Crisp Light, Dark, and Auto themes with an environment switcher showing live health dots, unified thread list, markdown chat transcript, and `⌘K` Command Palette.
- **4-Stage Setup Studio:** Streamlined `1. Target` → `2. Preflight` → `3. Configure` → `4. Deploy` workflow with live streaming terminal output and collapsible platform-specific advanced options.
- **Slide-Over Inspector:** Manage Overview, Settings, OpenClaw Workspace `.md` files, SSH tunnels, and Maintenance (`Repair`, `Audit`, `Update`, `Uninstall`) without leaving your conversation.
- **One-Click Auto-Authenticated Web UIs:** Clicking **Open Web UI** mints a fresh one-time pairing URL for OpenClaw (`openclaw dashboard --no-open --json --browser-only`) or uses Nod's `#access=` claim flow so your browser connects immediately with no manual token pasting.
- **Live Conversation Sync:** Conversations continued in either the OpenClaw Control UI or the n8n Nod Web UI automatically appear back in Clawnetes in real time.

### Fast Rust Core & Security
- **Cached Native Execution:** Pure-Rust local `PATH` resolution (prioritizing `nvm` Node 24/26 & Homebrew `node@24`), instant Unix socket discovery for Colima / OrbStack / Docker Desktop / Rancher, and native `std::fs` + TCP health checks.
- **Pooled SSH2 + Native SFTP:** Persistent SSH sessions with automatic reconnect and native SFTP file writes (`chmod 600`)—zero shell heredoc escaping issues.
- **Shared API Key Vault:** Provider keys used by any agent are saved to a local mode-`0600` vault and discovered across local OpenClaw, Hermes, and Nod configs, making them automatically selectable for other agents without re-entering.

## Remote-Refreshable Model Catalog

Clawnetes ships with a bundled offline model catalog and supports one-click live refresh from [`models.dev`](https://models.dev/api.json) (with automatic fallback to OpenRouter's public catalog and optional `CLAWNETES_MODEL_MANIFEST_URL` override), sorted newest-first with context and capability metadata:

### Cloud Providers
- **Google Gemini** — Gemini 4 (Neon, Hydrogen, Carbon), Gemini 3.8/3.6 Flash, Gemini 3.1 Pro, Gemma 4
- **Anthropic** — Claude Fable 5.2, Claude 5.5 (Opus, Sonnet, Haiku), Claude 5, Claude 4.x
- **OpenAI** — GPT-6.3 Astra, GPT-6.2 Sol/Astra, GPT-6.1 Terra/Sol, GPT-5.x series
- **xAI** — Grok 4.7, Grok 4.6, Grok 4.5, Grok 4.3, Grok 4.20
- **OpenRouter** — 200+ latest chat models across Mistral, DeepSeek, MiniMax, Kimi, GLM, Meta, Qwen, and more

### Local & Self-Hosted
- **Ollama** — Automatic local model detection with custom endpoint support
- **LM Studio** — Local OpenAI-compatible server detection
- **Custom OpenAI-Compatible** — Connect any local or hosted `/v1` endpoint

## Developer Setup (Building from Source)

**Prerequisites:**
- Node.js `v20+` (`v24+` recommended for local OpenClaw development)
- Rust toolchain via [rustup.rs](https://rustup.rs)

```bash
# 1. Clone the repository
git clone https://github.com/clawnetes/Clawnetes.git
cd Clawnetes

# 2. Install dependencies
npm ci

# 3. Run in development mode
npm run tauri dev

# 4. Build production desktop bundle
npm run tauri build

# 5. Run automated tests
cargo test --manifest-path src-tauri/Cargo.toml  # Rust core & adapter tests
npm test                                         # Vitest frontend & integration tests
npm run test:e2e                                 # Playwright 3x2 Local & SSH E2E matrix
```

## Architecture

- **Frontend (`src/`):** React 18, TypeScript, Vite, Tailwind CSS — capability-driven platform registry (`src/core/platforms.ts`), race-free `ConnectionSupervisor` (`src/core/transports/supervisor.ts`), custom portal-rendered `Select` and `ApiKeyPicker` components, and modular views (`Sidebar`, `WorkspaceView`, `SetupStudio`, `InspectorDrawer`, `CommandPalette`).
- **Backend (`src-tauri/src/`):** Rust + Tauri v2 — cached local environment & Docker discovery (`core/env.rs`), pooled SSH2 + SFTP (`core/ssh_pool.rs`), unified `ExecutionHost` (`core/host.rs`), `PlatformAdapter` trait (`core/adapter.rs`, `platforms/v2.rs`), live model catalog (`core/manifest.rs`), and mode-`0600` key vault (`core/keychain.rs`).
- **CI & Releases (`.github/workflows/`):**
  - `build.yml` runs on pushes and PRs to `main` to verify macOS `.dmg` and Windows `.msi` builds.
  - `release.yml` (`Manual Release`) runs on `workflow_dispatch` with a version tag (e.g., `v1.0.0`) to build and publish both desktop installers to GitHub Releases.

---
*Built by [AI Models Compass](https://x.com/aimodelscompass).*
