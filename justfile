# The command name - change this to whatever you want (e.g. "alfred")
name := "ai"

# Default recipe: build release
default: build-release

# Build in debug mode
build-debug:
    cargo build

# Build in release mode
build-release:
    cargo build --release

# Run in debug mode
run *args:
    cargo run --bin ai -- {{args}}

# Build and run
br *args: build-release
    ./target/release/ai {{args}}

# Install to local user with custom name
install-local: build-release
    #!/usr/bin/env sh
    echo "Stopping any running instances..."
    killall {{name}} 2>/dev/null || true
    killall cosmic-aid 2>/dev/null || true
    mkdir -p ~/.local/bin
    cp target/release/ai ~/.local/bin/{{name}}
    cp target/release/cosmic-aid ~/.local/bin/cosmic-aid
    echo "Installed as '{{name}}'"

# Install to system with custom name
install prefix="/usr/local": build-release
    install -Dm755 target/release/ai {{prefix}}/bin/{{name}}
    install -Dm755 target/release/cosmic-aid {{prefix}}/bin/cosmic-aid

# Check code with clippy
check:
    cargo clippy --all-targets

# Format code
fmt:
    cargo fmt --all

# Clean build artifacts
clean:
    cargo clean
