use anyhow::Result;
use clap::Parser;
use cosmic_ai_core::{llm::{Backend, LlmConfig, Message, StreamEvent}, router, system::SystemContext};
use crossterm::style::Stylize;
use std::io::{self, BufRead, Write};
use std::os::unix;
use std::path::PathBuf;
use std::process::Command;

#[derive(Parser)]
#[command(name = "ai", about = "Local-first AI assistant for Linux", long_about = "\
Local-first AI assistant for Linux

QUERY EXAMPLES:
  ai \"why is my wifi not working?\"
  ai \"what's using all my disk space?\"
  ai -b claude \"explain quantum computing\"

BUILT-IN COMMANDS (use as query text):
  login                                Guided setup for all AI providers
  login claude                         Set up Claude API key (with browser)
  login openai                         Set up OpenAI API key (with browser)
  login ollama                         Check ollama status and models
  logout claude / openai               Remove an API key
  show config                          Show current configuration
  models                               List available ollama models
  use <model>                          Switch ollama model (e.g. use llama3.2)
  set claude key <key>                 Set Claude API key directly
  set openai key <key>                 Set OpenAI API key directly
  set model claude <model>             Change Claude model
  set model openai <model>             Change OpenAI model
  call me <name>                       Rename the assistant
  run that / do it / go ahead          Run commands from last AI response

INTERACTIVE MODE (run with no arguments):
  quit / exit                          Exit interactive mode
  clear                                Start a new conversation
  context                              Show gathered system info
  history                              Show conversation history
  (all built-in commands above also work in interactive mode)
  (blank line submits; use \\\\ at end of line to continue)")]
struct Cli {
    /// Query to send (omit for interactive mode)
    query: Vec<String>,

    /// Force a specific backend: ollama, claude, openai
    #[arg(short, long)]
    backend: Option<String>,

    /// Skip gathering system context
    #[arg(long)]
    no_context: bool,

    /// Show system context and exit
    #[arg(long)]
    show_context: bool,

    /// Start a new conversation (ignore history)
    #[arg(long)]
    new: bool,

    /// Show conversation history
    #[arg(long)]
    history: bool,
}

// ─── First-run setup wizard ─────────────────────────────────────────────────

fn setup_wizard() -> Result<LlmConfig> {
    let stdin = io::stdin();
    let mut config = LlmConfig::default();

    println!("Welcome to cosmic-ai!");
    println!();
    println!("Let's get you set up. First, what would you like to call me?");
    println!("(e.g. alfred, jarvis, hal, or just press Enter for 'ai')");
    print!("> ");
    io::stdout().flush()?;

    let mut name = String::new();
    stdin.lock().read_line(&mut name)?;
    let name = name.trim();
    if !name.is_empty() {
        config.name = name.to_string();
    }

    if config.name != "ai" {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/root".into());
        let bin_dir = PathBuf::from(&home).join(".local/bin");
        let ai_bin = bin_dir.join("ai");
        let named_bin = bin_dir.join(&config.name);

        if ai_bin.exists() && !named_bin.exists() {
            std::fs::create_dir_all(&bin_dir)?;
            if unix::fs::symlink(&ai_bin, &named_bin).is_ok() {
                println!("Created ~/.local/bin/{} → ai", config.name);
            }
        }
    }

    println!();
    println!("Which ollama model would you like to use?");
    println!("(press Enter for '{}', or type a model name like 'llama3.2', 'qwen2', 'mistral')", config.ollama_model);
    print!("> ");
    io::stdout().flush()?;

    let mut model = String::new();
    stdin.lock().read_line(&mut model)?;
    let model = model.trim();
    if !model.is_empty() {
        config.ollama_model = model.to_string();
    }

    // Save config first so login commands can read/update it
    config.save()?;

    println!();
    println!("Now let's set up your AI backends.");
    println!("Ollama (local) is the primary — cloud providers are optional fallbacks.");
    println!();
    print!("Would you like to set up cloud AI providers now? [y/N] ");
    io::stdout().flush()?;

    let mut setup_cloud = String::new();
    stdin.lock().read_line(&mut setup_cloud)?;
    if setup_cloud.trim().eq_ignore_ascii_case("y") {
        // Check ollama status
        login_provider("ollama")?;

        println!("  {} Claude (Anthropic)", "─".dark_grey());
        print!("  Set up Claude API key? [y/N] ");
        io::stdout().flush()?;
        let mut ans = String::new();
        stdin.lock().read_line(&mut ans)?;
        if ans.trim().eq_ignore_ascii_case("y") {
            login_provider("claude")?;
        }

        println!("  {} OpenAI", "─".dark_grey());
        print!("  Set up OpenAI API key? [y/N] ");
        io::stdout().flush()?;
        let mut ans = String::new();
        stdin.lock().read_line(&mut ans)?;
        if ans.trim().eq_ignore_ascii_case("y") {
            login_provider("openai")?;
        }
    }

    // Reload config in case login_provider updated it
    config = LlmConfig::load()?;

    println!();
    println!("  {} Setup complete! I'm {}, your local AI assistant.", "✓".dark_green(), config.name);
    println!("  Run '{} --help' for usage, or just ask me anything.", config.name);
    println!("  Use '{} login' anytime to add or change API keys.", config.name);
    println!();

    Ok(config)
}

// ─── Login / API key setup ──────────────────────────────────────────────────

fn login_provider(provider: &str) -> Result<()> {
    let stdin = io::stdin();

    match provider {
        "claude" | "anthropic" => {
            println!();
            println!("  {} Claude (Anthropic) API Setup", "→".dark_cyan());
            println!();
            println!("  1. Go to: {}", "https://console.anthropic.com/settings/keys".underlined());
            println!("     (create an account if you don't have one)");
            println!("  2. Click \"Create Key\"");
            println!("  3. Copy the key (starts with sk-ant-)");
            println!();

            // Try to open the URL in a browser
            let _ = Command::new("xdg-open")
                .arg("https://console.anthropic.com/settings/keys")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();

            print!("  Paste your Claude API key: ");
            io::stdout().flush()?;

            let mut key = String::new();
            stdin.lock().read_line(&mut key)?;
            let key = key.trim();

            if key.is_empty() {
                println!("  Skipped.");
                return Ok(());
            }

            if !key.starts_with("sk-ant-") {
                println!("  {} That doesn't look like a Claude key (should start with sk-ant-)", "⚠".dark_yellow());
                print!("  Save anyway? [y/N] ");
                io::stdout().flush()?;
                let mut confirm = String::new();
                stdin.lock().read_line(&mut confirm)?;
                if !confirm.trim().eq_ignore_ascii_case("y") {
                    println!("  Not saved.");
                    return Ok(());
                }
            }

            let mut config = LlmConfig::load()?;
            config.claude_api_key = Some(key.to_string());
            config.save()?;

            // Quick validation
            print!("  Testing connection... ");
            io::stdout().flush()?;
            if test_claude_key(key) {
                println!("{}", "✓ connected".dark_green());
            } else {
                println!("{}", "✗ could not verify (key saved anyway)".dark_yellow());
            }
            println!();
        }

        "openai" => {
            println!();
            println!("  {} OpenAI API Setup", "→".dark_cyan());
            println!();
            println!("  1. Go to: {}", "https://platform.openai.com/api-keys".underlined());
            println!("     (create an account if you don't have one)");
            println!("  2. Click \"Create new secret key\"");
            println!("  3. Copy the key (starts with sk-)");
            println!();

            let _ = Command::new("xdg-open")
                .arg("https://platform.openai.com/api-keys")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();

            print!("  Paste your OpenAI API key: ");
            io::stdout().flush()?;

            let mut key = String::new();
            stdin.lock().read_line(&mut key)?;
            let key = key.trim();

            if key.is_empty() {
                println!("  Skipped.");
                return Ok(());
            }

            if !key.starts_with("sk-") {
                println!("  {} That doesn't look like an OpenAI key (should start with sk-)", "⚠".dark_yellow());
                print!("  Save anyway? [y/N] ");
                io::stdout().flush()?;
                let mut confirm = String::new();
                stdin.lock().read_line(&mut confirm)?;
                if !confirm.trim().eq_ignore_ascii_case("y") {
                    println!("  Not saved.");
                    return Ok(());
                }
            }

            let mut config = LlmConfig::load()?;
            config.openai_api_key = Some(key.to_string());
            config.save()?;

            print!("  Testing connection... ");
            io::stdout().flush()?;
            if test_openai_key(key) {
                println!("{}", "✓ connected".dark_green());
            } else {
                println!("{}", "✗ could not verify (key saved anyway)".dark_yellow());
            }
            println!();
        }

        "ollama" => {
            println!();
            println!("  {} Ollama Setup", "→".dark_cyan());
            println!();
            println!("  Ollama runs locally — no API key needed.");
            println!();
            println!("  Install: curl -fsSL https://ollama.com/install.sh | sh");
            println!("  Start:   systemctl start ollama");
            println!("  Pull:    ollama pull llama3.2");
            println!();

            let config = LlmConfig::load()?;
            print!("  Checking ollama at {}... ", config.ollama_url);
            io::stdout().flush()?;

            let output = Command::new("curl")
                .args(["-s", "-m", "3", &format!("{}/api/tags", config.ollama_url)])
                .output();

            match output {
                Ok(o) if o.status.success() => {
                    let text = String::from_utf8_lossy(&o.stdout);
                    if let Ok(data) = serde_json::from_str::<serde_json::Value>(&text) {
                        let models: Vec<&str> = data["models"]
                            .as_array()
                            .map(|arr| arr.iter().filter_map(|m| m["name"].as_str()).collect())
                            .unwrap_or_default();
                        if models.is_empty() {
                            println!("{}", "✓ running (no models pulled yet)".dark_yellow());
                            println!("  Run: ollama pull llama3.2");
                        } else {
                            println!("{}", "✓ running".dark_green());
                            println!("  Available models: {}", models.join(", "));
                        }
                    } else {
                        println!("{}", "✓ running".dark_green());
                    }
                }
                _ => {
                    println!("{}", "✗ not reachable".red());
                    println!("  Try: systemctl start ollama");
                }
            }
            println!();
        }

        _ => {
            println!("Unknown provider: {}. Use: login claude, login openai, or login ollama", provider);
        }
    }

    Ok(())
}

fn test_claude_key(key: &str) -> bool {
    let output = Command::new("curl")
        .args([
            "-s", "-m", "5",
            "-H", &format!("x-api-key: {}", key),
            "-H", "anthropic-version: 2023-06-01",
            "https://api.anthropic.com/v1/models",
        ])
        .output();

    match output {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout);
            // A valid key returns model list, invalid returns error
            !text.contains("invalid") && !text.contains("authentication_error") && o.status.success()
        }
        Err(_) => false,
    }
}

fn test_openai_key(key: &str) -> bool {
    let output = Command::new("curl")
        .args([
            "-s", "-m", "5",
            "-H", &format!("Authorization: Bearer {}", key),
            "https://api.openai.com/v1/models?limit=1",
        ])
        .output();

    match output {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout);
            !text.contains("invalid_api_key") && o.status.success()
        }
        Err(_) => false,
    }
}

fn login_all() -> Result<()> {
    println!();
    println!("  {} Cloud AI Provider Setup", "→".dark_cyan());
    println!("  These are optional fallbacks when ollama can't handle a query.");
    println!();

    login_provider("ollama")?;
    login_provider("claude")?;
    login_provider("openai")?;

    println!("  {}", "Setup complete! Use 'show config' to see your configuration.".dark_green());
    println!();
    Ok(())
}

// ─── Config commands ────────────────────────────────────────────────────────

fn try_config_command(input: &str) -> Result<bool> {
    let lower = input.to_lowercase();
    let words: Vec<&str> = input.split_whitespace().collect();

    // "login" / "login claude" / "login openai" / "login ollama"
    if lower == "login" || lower == "login all" || lower == "setup" {
        login_all()?;
        return Ok(true);
    }
    if lower.starts_with("login ") && words.len() == 2 {
        login_provider(words[1])?;
        return Ok(true);
    }
    if lower == "logout claude" || lower == "logout openai" {
        let mut config = LlmConfig::load()?;
        if lower.contains("claude") {
            config.claude_api_key = None;
            config.save()?;
            println!("Claude API key removed.");
        } else {
            config.openai_api_key = None;
            config.save()?;
            println!("OpenAI API key removed.");
        }
        return Ok(true);
    }

    if lower.contains("show config") || lower.contains("show settings") || lower == "config" {
        let config = LlmConfig::load()?;
        println!("Configuration (~/.config/cosmic-ai/config.json):\n");
        println!("  Name:          {}", config.name);
        println!("  Ollama URL:    {}", config.ollama_url);
        println!("  Ollama model:  {}", config.ollama_model);
        println!("  Claude model:  {}", config.claude_model);
        println!("  Claude key:    {}", if config.claude_api_key.is_some() { "set" } else { "not set" });
        println!("  OpenAI model:  {}", config.openai_model);
        println!("  OpenAI key:    {}", if config.openai_api_key.is_some() { "set" } else { "not set" });
        return Ok(true);
    }

    if lower.starts_with("use ") && words.len() == 2 {
        let target = words[1];
        let mut config = LlmConfig::load()?;
        match target.to_lowercase().as_str() {
            "claude" | "openai" => {}
            _ => {
                config.ollama_model = target.to_string();
                config.save()?;
                println!("Ollama model set to: {}", target);
                return Ok(true);
            }
        }
    }

    if (lower.contains("claude") || lower.contains("openai")) && lower.contains("key") {
        if let Some(key) = words.iter().find(|w| w.len() > 20 && !w.contains("key")) {
            let mut config = LlmConfig::load()?;
            if lower.contains("claude") {
                config.claude_api_key = Some(key.to_string());
                config.save()?;
                println!("Claude API key set.");
                return Ok(true);
            } else if lower.contains("openai") {
                config.openai_api_key = Some(key.to_string());
                config.save()?;
                println!("OpenAI API key set.");
                return Ok(true);
            }
        } else {
            if lower.contains("remove") || lower.contains("delete") || lower.contains("clear") {
                let mut config = LlmConfig::load()?;
                if lower.contains("claude") {
                    config.claude_api_key = None;
                    config.save()?;
                    println!("Claude API key removed.");
                } else {
                    config.openai_api_key = None;
                    config.save()?;
                    println!("OpenAI API key removed.");
                }
                return Ok(true);
            }
            println!("Please include the API key, e.g.:");
            if lower.contains("claude") {
                println!("  ai set claude key sk-ant-...");
            } else {
                println!("  ai set openai key sk-...");
            }
            return Ok(true);
        }
    }

    if lower.contains("set") && lower.contains("model") {
        let mut config = LlmConfig::load()?;
        if let Some(model_name) = words.last() {
            if lower.contains("claude") {
                config.claude_model = model_name.to_string();
                config.save()?;
                println!("Claude model set to: {}", model_name);
                return Ok(true);
            } else if lower.contains("openai") {
                config.openai_model = model_name.to_string();
                config.save()?;
                println!("OpenAI model set to: {}", model_name);
                return Ok(true);
            } else {
                config.ollama_model = model_name.to_string();
                config.save()?;
                println!("Ollama model set to: {}", model_name);
                return Ok(true);
            }
        }
    }

    if (lower.starts_with("call me ") || lower.starts_with("set name ")) && words.len() >= 3 {
        let new_name = words.last().unwrap().to_string();
        let mut config = LlmConfig::load()?;
        let old_name = config.name.clone();
        config.name = new_name.clone();
        config.save()?;

        let home = std::env::var("HOME").unwrap_or_else(|_| "/root".into());
        let bin_dir = PathBuf::from(&home).join(".local/bin");
        let ai_bin = bin_dir.join("ai");
        let named_bin = bin_dir.join(&new_name);
        if ai_bin.exists() && !named_bin.exists() {
            let _ = unix::fs::symlink(&ai_bin, &named_bin);
        }
        if old_name != "ai" && old_name != new_name {
            let old_bin = bin_dir.join(&old_name);
            if old_bin.is_symlink() {
                let _ = std::fs::remove_file(&old_bin);
            }
        }

        println!("I'm now called '{}'. You can use that name to invoke me.", new_name);
        return Ok(true);
    }

    if lower == "list models" || lower == "show models" || lower == "models" {
        println!("Fetching ollama models...");
        let output = Command::new("ollama").arg("list").output();
        match output {
            Ok(o) => print!("{}", String::from_utf8_lossy(&o.stdout)),
            Err(_) => println!("Could not reach ollama."),
        }
        return Ok(true);
    }

    Ok(false)
}

// ─── History ────────────────────────────────────────────────────────────────

fn history_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".into());
    PathBuf::from(home).join(".local/share/cosmic-ai/history.json")
}

fn load_history() -> Vec<Message> {
    let path = history_path();
    if path.exists() {
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    } else {
        Vec::new()
    }
}

fn save_history(messages: &[Message]) -> Result<()> {
    let path = history_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let to_save = if messages.len() > 100 {
        &messages[messages.len() - 100..]
    } else {
        messages
    };
    std::fs::write(&path, serde_json::to_string_pretty(to_save)?)?;
    Ok(())
}

// ─── Command execution ─────────────────────────────────────────────────────

fn is_run_request(input: &str) -> bool {
    let input = input.to_lowercase();
    let patterns = [
        "run that", "run it", "do it", "run them", "execute that", "execute it",
        "yes run", "yes do", "go ahead", "run the command", "run the commands",
        "run those", "execute those", "yes please", "please run",
    ];
    patterns.iter().any(|p| input.contains(p))
}

fn run_commands_from_history(messages: &[Message]) -> Result<bool> {
    if let Some(last) = messages.iter().rev().find(|m| m.role == "assistant") {
        let commands = extract_shell_blocks(&last.content);
        if commands.is_empty() {
            println!("No commands found in the last response.");
            return Ok(false);
        }
        for cmd in &commands {
            offer_single_command(cmd)?;
        }
        Ok(true)
    } else {
        println!("No previous AI response to run commands from.");
        Ok(false)
    }
}

fn extract_shell_blocks(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut in_block = false;
    let mut block_lang = String::new();
    let mut block_lines: Vec<String> = Vec::new();

    for line in text.lines() {
        if line.starts_with("```") && !in_block {
            in_block = true;
            block_lang = line.trim_start_matches('`').trim().to_lowercase();
            block_lines.clear();
        } else if line.starts_with("```") && in_block {
            in_block = false;
            if is_shell_block(&block_lang) && !block_lines.is_empty() {
                blocks.push(block_lines.join("\n"));
            }
        } else if in_block {
            block_lines.push(line.to_string());
        }
    }
    blocks
}

fn offer_to_run_commands(response: &str) -> Result<()> {
    for cmd in &extract_shell_blocks(response) {
        offer_single_command(cmd)?;
    }
    Ok(())
}

fn is_shell_block(lang: &str) -> bool {
    matches!(lang, "" | "bash" | "sh" | "shell" | "zsh" | "console" | "terminal")
}

fn offer_single_command(cmd: &str) -> Result<()> {
    let has_sudo = cmd.lines().any(|l| l.trim().starts_with("sudo"));

    println!("\n  Run this command?");
    for line in cmd.lines() {
        println!("  {} {}", "$ ".dark_yellow(), line);
    }
    if has_sudo {
        println!("  (contains sudo — will need your password)");
    }
    print!("  [y/N] ");
    io::stdout().flush()?;

    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer)?;

    if answer.trim().eq_ignore_ascii_case("y") {
        println!();
        for line in cmd.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            println!("  {} {}", "$ ".dark_yellow(), line);
            let output = Command::new("bash")
                .arg("-c")
                .arg(line)
                .stdout(std::process::Stdio::inherit())
                .stderr(std::process::Stdio::inherit())
                .status();

            match output {
                Ok(status) => {
                    if !status.success() {
                        eprintln!("  Command exited with status: {}", status);
                        break;
                    }
                }
                Err(e) => {
                    eprintln!("  Failed to run command: {}", e);
                    break;
                }
            }
        }
        println!();
    }

    Ok(())
}

// ─── Spinner ────────────────────────────────────────────────────────────────

struct Spinner {
    #[allow(dead_code)]
    handle: Option<tokio::task::JoinHandle<()>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Spinner {
    fn start(label: &str) -> Self {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_clone = stop.clone();
        let label = label.to_string();
        let handle = tokio::spawn(async move {
            let frames = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
            let mut i = 0;
            loop {
                if stop_clone.load(std::sync::atomic::Ordering::Relaxed) {
                    // Clear spinner line
                    eprint!("\r\x1b[K");
                    let _ = io::stderr().flush();
                    break;
                }
                eprint!("\r\x1b[2m{} {}\x1b[0m", frames[i % frames.len()], label);
                let _ = io::stderr().flush();
                i += 1;
                tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            }
        });
        Self { handle: Some(handle), stop }
    }

    fn stop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        self.stop();
    }
}

// ─── Markdown rendering ────────────────────────────────────────────────────

#[allow(dead_code)]
fn render_markdown(text: &str) {
    // Get terminal width
    let width = crossterm::terminal::size().map(|(w, _)| w as usize).unwrap_or(80);
    let skin = termimad::MadSkin::default();
    let rendered = skin.text(text, Some(width));
    print!("{}", rendered);
}

// ─── Streaming output ──────────────────────────────────────────────────────

/// Stream a response from the LLM, printing tokens as they arrive.
/// Returns the full accumulated response text and the backend used.
async fn stream_response(
    config: &LlmConfig,
    messages: &[Message],
    preferred: Option<Backend>,
    context: Option<&SystemContext>,
) -> Result<(String, Backend)> {
    let mut spinner = Spinner::start("thinking...");

    let mut rx = router::query_stream(config, messages, preferred, context).await?;

    let mut full_response = String::new();
    let mut backend_used = Backend::Ollama;
    let mut first_token = true;

    while let Some(event) = rx.recv().await {
        match event {
            StreamEvent::Token(token) => {
                if first_token {
                    spinner.stop();
                    // Small delay to let spinner clear
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    first_token = false;
                }
                print!("{}", token);
                io::stdout().flush()?;
                full_response.push_str(&token);
            }
            StreamEvent::Done(backend) => {
                backend_used = backend;
                break;
            }
            StreamEvent::Error(e) => {
                spinner.stop();
                return Err(anyhow::anyhow!("Stream error: {}", e));
            }
        }
    }

    if !full_response.is_empty() {
        println!(); // newline after streaming
    }

    Ok((full_response, backend_used))
}

// ─── Multi-line input ───────────────────────────────────────────────────────

/// Read multi-line input from stdin.
/// - Empty line submits the input
/// - Line ending with \ continues to next line
/// Returns None on EOF
fn read_multiline_input(prompt: &str) -> Option<String> {
    let stdin = io::stdin();
    let mut lines = Vec::new();
    let mut first = true;

    loop {
        if first {
            print!("{}", prompt);
            first = false;
        } else {
            print!("  {} ", "...".dark_grey());
        }
        io::stdout().flush().ok()?;

        let mut line = String::new();
        if stdin.lock().read_line(&mut line).ok()? == 0 {
            return None; // EOF
        }

        let trimmed = line.trim_end_matches('\n').trim_end_matches('\r');

        // Empty line on first input = skip, on subsequent = submit
        if trimmed.is_empty() {
            if lines.is_empty() {
                first = true;
                continue;
            }
            break;
        }

        // Line continuation with backslash
        if trimmed.ends_with('\\') {
            lines.push(trimmed[..trimmed.len() - 1].to_string());
            continue;
        }

        lines.push(trimmed.to_string());

        // Single line input: submit immediately (most common case)
        // Multi-line only happens with \ continuation or when pasting
        if lines.len() == 1 {
            break;
        }
    }

    let result = lines.join("\n").trim().to_string();
    if result.is_empty() { None } else { Some(result) }
}

// ─── Main ───────────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("cosmic_ai=info".parse()?)
        )
        .without_time()
        .with_target(false)
        .init();

    let cli = Cli::parse();

    let config = if !LlmConfig::exists() {
        setup_wizard()?
    } else {
        LlmConfig::load()?
    };

    if cli.show_context {
        let ctx = SystemContext::gather()?;
        println!("{}", ctx.as_prompt());
        return Ok(());
    }

    if cli.history {
        let messages = load_history();
        if messages.is_empty() {
            println!("No conversation history.");
        } else {
            for msg in &messages {
                let prefix = if msg.role == "user" { "you" } else { &config.name };
                println!("{} {}\n", format!("{}›", prefix).dark_cyan(), msg.content);
            }
        }
        return Ok(());
    }

    let context = if cli.no_context {
        None
    } else {
        Some(SystemContext::gather()?)
    };

    let preferred = cli.backend.as_deref().and_then(parse_backend);

    if cli.query.is_empty() {
        interactive_mode(&config, preferred, context.as_ref(), cli.new).await
    } else {
        let query = cli.query.join(" ");
        if try_config_command(&query)? {
            return Ok(());
        }
        if is_run_request(&query) {
            let messages = load_history();
            run_commands_from_history(&messages)?;
            return Ok(());
        }
        one_shot(&config, preferred, context.as_ref(), &query, cli.new).await
    }
}

fn parse_backend(s: &str) -> Option<Backend> {
    match s.to_lowercase().as_str() {
        "ollama" | "local" => Some(Backend::Ollama),
        "claude" => Some(Backend::Claude),
        "openai" => Some(Backend::OpenAI),
        _ => None,
    }
}

async fn one_shot(
    config: &LlmConfig,
    preferred: Option<Backend>,
    context: Option<&SystemContext>,
    query: &str,
    new: bool,
) -> Result<()> {
    let mut messages = if new { Vec::new() } else { load_history() };

    messages.push(Message {
        role: "user".into(),
        content: query.into(),
    });

    println!();
    let (response_text, backend) = stream_response(config, &messages, preferred, context).await?;

    // Show backend indicator
    eprintln!("\n{}", format!("[{}]", backend).dark_grey());

    offer_to_run_commands(&response_text)?;

    messages.push(Message {
        role: "assistant".into(),
        content: response_text,
    });
    save_history(&messages)?;

    Ok(())
}

async fn interactive_mode(
    config: &LlmConfig,
    preferred: Option<Backend>,
    context: Option<&SystemContext>,
    new: bool,
) -> Result<()> {
    let mut messages = if new { Vec::new() } else { load_history() };

    println!();
    println!("  {} {}", config.name.clone().bold(), "interactive mode".dark_grey());
    println!("  {} {}", "commands:".dark_grey(), "quit · clear · context · history · run that".dark_grey());
    if !messages.is_empty() {
        println!("  {}", format!("(resumed {} messages, use --new to start fresh)", messages.len()).dark_grey());
    }
    println!();

    let prompt = format!("{}› ", "you".dark_cyan());

    loop {
        let input = match read_multiline_input(&prompt) {
            Some(s) => s,
            None => break,
        };

        match input.as_str() {
            "quit" | "exit" => break,
            "clear" => {
                messages.clear();
                save_history(&messages)?;
                println!("  {}\n", "Conversation cleared.".dark_grey());
                continue;
            }
            "context" => {
                if let Some(ctx) = context {
                    println!("{}\n", ctx.as_prompt());
                } else {
                    println!("No system context loaded.\n");
                }
                continue;
            }
            "history" => {
                if messages.is_empty() {
                    println!("  {}\n", "No conversation history.".dark_grey());
                } else {
                    for msg in &messages {
                        let prefix = if msg.role == "user" { "you" } else { &config.name };
                        println!("{} {}\n", format!("{}›", prefix).dark_cyan(), msg.content);
                    }
                }
                continue;
            }
            s if is_run_request(s) => {
                run_commands_from_history(&messages)?;
                continue;
            }
            s if try_config_command(s)? => {
                continue;
            }
            _ => {}
        }

        messages.push(Message {
            role: "user".into(),
            content: input.clone(),
        });

        println!();
        match stream_response(config, &messages, preferred, context).await {
            Ok((response_text, backend)) => {
                eprintln!("{}", format!("[{}]", backend).dark_grey());

                offer_to_run_commands(&response_text)?;

                messages.push(Message {
                    role: "assistant".into(),
                    content: response_text,
                });
                save_history(&messages)?;
                println!();
            }
            Err(e) => {
                eprintln!("{}\n", format!("Error: {}", e).red());
                messages.pop();
            }
        }
    }

    Ok(())
}
