# cosmic-ai

A local-first AI assistant for Linux, designed for the COSMIC desktop environment. Uses a local LLM (via ollama) as the primary backend, with optional cloud fallback to Claude or OpenAI when the local model can't handle a query or when explicitly requested.

Built to help with real system problems — even when you're stuck at a text-only terminal with no internet.

## Features

- **Local-first**: Queries ollama by default, works fully offline
- **Cloud fallback**: Optionally falls back to Claude (Anthropic) or OpenAI when configured
- **System-aware**: Automatically gathers system context (failed services, disk usage, memory, recent errors, network status) and includes it in every query
- **Conversation history**: Maintains context across queries, persisted to disk
- **Command execution**: Detects shell commands in AI responses and offers to run them with `[y/N]` confirmation
- **"Run that" follow-up**: Say "run that", "do it", or "go ahead" to execute commands from the last response
- **Natural language config**: Set API keys, change models, and manage settings conversationally (e.g. `ai set claude key sk-ant-...`)
- **First-run setup wizard**: On first launch, asks what you'd like to name your assistant and creates a command alias
- **D-Bus daemon**: Background service (`cosmic-aid`) exposes AI capabilities over D-Bus for integration with desktop applets and other tools
- **Customizable name**: Call it whatever you want — `alfred`, `jarvis`, `hal`, or just `ai`

## Architecture

```
cosmic-ai/
  crates/
    cosmic-ai-core/    # Shared library: LLM backends, system context, routing
    cosmic-ai-cli/     # CLI tool (binary: ai)
    cosmic-ai-daemon/  # D-Bus daemon (binary: cosmic-aid)
```

- **cosmic-ai-core**: LLM query functions (ollama, Claude, OpenAI), system context gathering, smart routing
- **cosmic-ai-cli**: Interactive and one-shot CLI, conversation history, command execution, config management
- **cosmic-ai-daemon**: D-Bus service at `org.cosmicai.Daemon` with `ask()`, `system_context()`, and `available_backends()` methods

## Prerequisites

### Required

- **Rust** (edition 2024, i.e. rustc 1.85+)
  ```bash
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

- **ollama** — local LLM runtime
  ```bash
  curl -fsSL https://ollama.com/install.sh | sh
  ```
  Then pull a model:
  ```bash
  ollama pull llama3.2
  ```

- **just** — command runner (used for build/install)
  ```bash
  cargo install just
  ```
  Or via your package manager:
  ```bash
  # Ubuntu/Debian
  sudo apt install just
  # Arch
  sudo pacman -S just
  # Fedora
  sudo dnf install just
  ```

### Required system packages

These are needed for building dependencies (TLS, D-Bus bindings):

```bash
# Ubuntu / Debian / Tuxedo OS
sudo apt install pkg-config libssl-dev libdbus-1-dev build-essential

# Fedora
sudo dnf install pkg-config openssl-devel dbus-devel gcc

# Arch
sudo pacman -S pkg-config openssl dbus base-devel
```

### Optional

- **Claude API key** — for Claude fallback ([get one here](https://console.anthropic.com/))
- **OpenAI API key** — for OpenAI fallback ([get one here](https://platform.openai.com/api-keys))

### AMD GPU acceleration (optional)

If you have an AMD GPU and want ollama to use it:

1. Install ROCm: follow [AMD's ROCm installation guide](https://rocm.docs.amd.com/)
2. For newer AMD APUs (e.g. Radeon 880M / gfx1150), you may need a GFX version override:
   ```bash
   sudo mkdir -p /etc/systemd/system/ollama.service.d
   sudo tee /etc/systemd/system/ollama.service.d/override.conf <<EOF
   [Service]
   Environment="HSA_OVERRIDE_GFX_VERSION=11.0.0"
   EOF
   sudo systemctl daemon-reload
   sudo systemctl restart ollama
   ```

## Building

```bash
git clone https://github.com/reality2-roycdavies/cosmic-ai.git
cd cosmic-ai
just build-release
```

## Installation

### Local user install (recommended)

Installs to `~/.local/bin/`:

```bash
just install-local
```

Make sure `~/.local/bin` is in your `PATH`:
```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.bashrc
source ~/.bashrc
```

### System-wide install

```bash
just install
```

This installs to `/usr/local/bin/`. To change the prefix:
```bash
just install prefix=/usr
```

## First run

On first launch, the setup wizard will run:

```
$ ai
Welcome to cosmic-ai!

Let's get you set up. First, what would you like to call me?
(e.g. alfred, jarvis, hal, or just press Enter for 'ai')
> alfred

Which ollama model would you like to use?
(press Enter for 'qwen2', or type a model name like 'llama3.2', 'qwen2', 'mistral')
> llama3.2

Do you have a Claude API key? (paste it or press Enter to skip)
>

Do you have an OpenAI API key? (paste it or press Enter to skip)
>

Setup complete! I'm alfred, your local AI assistant.
Run 'alfred --help' for usage, or just ask me anything.
```

After setup, you can use the name you chose:
```bash
alfred "why is my wifi not working?"
```

## Usage

### One-shot query

```bash
ai "what's using all my disk space?"
ai "how do I fix a broken grub bootloader?"
ai "write me a bash script to batch rename files"
```

### Interactive mode

```bash
ai
```

Interactive commands:
- `quit` / `exit` — exit
- `clear` — start a new conversation
- `context` — show gathered system info
- `history` — show conversation history
- `run that` / `do it` / `go ahead` — run commands from last response

### Force a specific backend

```bash
ai -b claude "explain quantum computing"
ai -b ollama "list my running services"
ai -b openai "write a haiku about linux"
```

### Other flags

```bash
ai --new "fresh question"     # Ignore conversation history
ai --show-context             # Show system context and exit
ai --history                  # Show conversation history
```

## Configuration

Config is stored at `~/.config/cosmic-ai/config.json`.

### Natural language config commands

```bash
ai show config                      # Show current configuration
ai models                           # List available ollama models
ai use llama3.2                     # Switch ollama model
ai set claude key sk-ant-xxx...     # Set Claude API key
ai set openai key sk-xxx...         # Set OpenAI API key
ai set model claude claude-sonnet-5-5   # Change Claude model
ai clear claude key                 # Remove Claude API key
ai call me jarvis                   # Rename the assistant
```

### Config file format

```json
{
  "name": "alfred",
  "ollama_url": "http://localhost:11434",
  "ollama_model": "llama3.2",
  "claude_api_key": null,
  "claude_model": "claude-opus-5-5",
  "openai_api_key": null,
  "openai_model": "gpt-4o"
}
```

## D-Bus daemon

The daemon (`cosmic-aid`) exposes an AI interface over D-Bus for desktop integration:

```bash
# Start the daemon
cosmic-aid

# Query via D-Bus (from another terminal or application)
busctl --user call org.cosmicai.Daemon /org/cosmicai/Daemon org.cosmicai.Daemon Ask s "why is my fan so loud?"
busctl --user call org.cosmicai.Daemon /org/cosmicai/Daemon org.cosmicai.Daemon SystemContext
busctl --user call org.cosmicai.Daemon /org/cosmicai/Daemon org.cosmicai.Daemon AvailableBackends
```

## Data locations

| Path | Description |
|------|-------------|
| `~/.config/cosmic-ai/config.json` | Configuration |
| `~/.local/share/cosmic-ai/history.json` | Conversation history (last 100 messages) |

## How routing works

1. If a specific backend is requested (`-b claude`), try that first
2. Otherwise, try in order: **ollama** → **Claude** → **OpenAI**
3. If ollama is unreachable, automatically fall back to cloud backends (if API keys are configured)
4. If nothing is available, print an error suggesting `systemctl start ollama`

## License

[GNU GPL version 3](LICENSE)
