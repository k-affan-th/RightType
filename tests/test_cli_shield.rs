use righttype::code::{is_cli_syntax_token, LexicalState, LexicalTracker};
use righttype::decoder::{DecodeAction, DualHypothesisDecoder};
use righttype::domain::{DOMAIN_GENERAL, DOMAIN_PROGRAMMING, DOMAIN_TERMINAL, DomainManager};
use righttype::momentum::LanguageBias;

#[test]
fn test_cli_flags_recognition() {
    let flags = [
        "-v", "-V", "-h", "-help", "--help", "--version",
        "-rf", "-la", "-al", "-p", "-d", "-it", "-i", "-t",
        "--all", "--force", "--dry-run", "--verbose", "--quiet",
        "--config", "--port", "--output", "--format", "--namespace",
        "--tail", "--follow", "--depth", "--branch", "--release",
        "--features", "--no-default-features", "--bin", "--test",
        "-m", "-a", "-s", "-u", "-x", "-z", "-j", "-C",
    ];
    for flag in flags {
        assert!(
            is_cli_syntax_token(flag),
            "CLI flag '{flag}' must be recognized as CLI syntax"
        );
    }
}

#[test]
fn test_cli_paths_and_files() {
    let paths = [
        "/", "\\", "./", "../", ".\\", "..\\", "~", "~/repo",
        "/etc/nginx/nginx.conf", "/usr/local/bin", "/var/log/syslog",
        "C:\\Windows\\System32", "D:\\GitHub\\RightType", "D:/GitHub/RightType",
        "src/main.rs", "src/lib.rs", "tests/test_cli_shield.rs",
        "./build/output.log", "../parent/file.txt",
        "package.json", "package-lock.json", "Cargo.toml", "Cargo.lock",
        "docker-compose.yml", "deployment.yaml", "config.toml",
        "script.sh", "run.ps1", "build.bat", "setup.cmd",
        "app.exe", "library.dll", "module.so", "archive.tar.gz", "bundle.zip",
        "index.ts", "main.py", "server.js", "main.go", "app.cpp", "header.h",
    ];
    for path in paths {
        assert!(
            is_cli_syntax_token(path),
            "CLI path or file '{path}' must be recognized as CLI syntax"
        );
    }
}

#[test]
fn test_environment_variables_and_operators() {
    let env_vars = [
        "$VAR", "$PATH", "$HOME", "$USER", "$SHELL", "${PORT}",
        "${DATABASE_URL}", "$CI", "$NODE_ENV", "$RUST_LOG",
        "%PATH%", "%USERPROFILE%", "%TEMP%", "%APPDATA%", "%SYSTEMROOT%",
    ];
    for env in env_vars {
        assert!(
            is_cli_syntax_token(env),
            "Environment variable '{env}' must be recognized as CLI syntax"
        );
    }

    let operators = ["|", "||", "&&", ">", ">>", "<", "<<", "2>&1", ";", "&"];
    for op in operators {
        assert!(
            is_cli_syntax_token(op),
            "Shell operator '{op}' must be recognized as CLI syntax"
        );
    }
}

#[test]
fn test_core_cli_commands() {
    let tools = [
        "git", "gh", "svn", "hg",
        "docker", "podman", "kubectl", "helm", "terraform", "aws", "gcloud", "az",
        "cargo", "rustc", "rustup", "npm", "pnpm", "yarn", "npx",
        "pip", "python", "python3", "py", "node", "deno", "bun", "go",
        "make", "cmake", "gradle", "mvn", "dotnet", "gem", "composer",
        "cd", "ls", "dir", "pwd", "mkdir", "rm", "rmdir", "cp", "mv", "cat", "type",
        "grep", "find", "curl", "wget", "ssh", "scp", "tar", "zip", "unzip",
        "chmod", "chown", "sudo", "kill", "ps", "top", "echo", "clear", "cls",
        "exit", "history", "man", "apt", "brew", "choco", "winget",
        "pwsh", "powershell", "cmd", "bash", "zsh", "sh",
    ];
    for tool in tools {
        assert!(
            is_cli_syntax_token(tool),
            "CLI command '{tool}' must be recognized as CLI syntax"
        );
    }
}

#[test]
fn test_decoder_preserves_cli_syntax_tokens() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    let domain = DOMAIN_PROGRAMMING;

    let cli_tokens = [
        "git", "status", "commit", "-m", "-v", "--version",
        "docker", "run", "-d", "-p", "8080:80", "--name",
        "cargo", "test", "--release", "--features",
        "kubectl", "get", "pods", "-n", "kube-system",
        "npm", "run", "dev", "pnpm", "install",
        "./build.sh", "C:\\Users\\app", "/usr/bin/env",
        "$PORT", "%PATH%", "|", "&&", ">",
    ];

    for token in cli_tokens {
        let action_mid = decoder.evaluate(token, false, bias, domain);
        let action_bnd = decoder.evaluate(token, true, bias, domain);
        assert_eq!(
            action_mid,
            DecodeAction::KeepAsIs,
            "CLI token '{token}' mid-word must be preserved as KeepAsIs"
        );
        assert_eq!(
            action_bnd,
            DecodeAction::KeepAsIs,
            "CLI token '{token}' at boundary must be preserved as KeepAsIs"
        );
    }
}

#[test]
fn test_lexical_tracker_state_transitions() {
    let mut tracker = LexicalTracker::new();
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());

    // 1. Line comments in C/Rust (//)
    tracker.observe_char('/');
    assert_eq!(tracker.state(), LexicalState::Code);
    tracker.observe_char('/');
    assert_eq!(tracker.state(), LexicalState::LineComment);
    assert!(tracker.is_prose());
    // Typing text inside line comment
    for c in " this is a comment".chars() {
        tracker.observe_char(c);
        assert!(tracker.is_prose());
    }
    // Newline ends line comment
    tracker.observe_char('\n');
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());

    // 2. Python / Bash line comment (#)
    tracker.observe_char('#');
    assert_eq!(tracker.state(), LexicalState::LineComment);
    assert!(tracker.is_prose());
    tracker.observe_char('\r');
    assert_eq!(tracker.state(), LexicalState::Code);

    // 3. Block comment (/* ... */)
    tracker.observe_char('/');
    tracker.observe_char('*');
    assert_eq!(tracker.state(), LexicalState::BlockComment);
    assert!(tracker.is_prose());
    for c in " multi-line\n comment * still in comment ".chars() {
        tracker.observe_char(c);
        assert!(tracker.is_prose());
    }
    // End block comment
    tracker.observe_char('*');
    tracker.observe_char('/');
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());

    // 4. Double-quoted string ("hello \"world\"")
    tracker.observe_char('"');
    assert_eq!(tracker.state(), LexicalState::String('"'));
    assert!(tracker.is_prose());
    for c in "hello ".chars() {
        tracker.observe_char(c);
        assert!(tracker.is_prose());
    }
    // Escaped quote
    tracker.observe_char('\\');
    tracker.observe_char('"');
    assert_eq!(tracker.state(), LexicalState::String('"'));
    // Closing quote
    tracker.observe_char('"');
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());

    // 5. Template literal string (`hello`)
    tracker.observe_char('`');
    assert_eq!(tracker.state(), LexicalState::String('`'));
    assert!(tracker.is_prose());
    tracker.observe_char('`');
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());
}

#[test]
fn test_terminal_domain_classification() {
    let dm = DomainManager::new();
    assert_eq!(dm.current_domain(), DOMAIN_GENERAL);

    // L1 process classification for terminals
    let terminal_exes = [
        "wt.exe", "powershell.exe", "pwsh.exe", "cmd.exe",
        "windowsterminal.exe", "alacritty.exe", "wezterm-gui.exe",
        "mintty.exe", "conhost.exe", "warp.exe"
    ];
    for exe in terminal_exes {
        dm.update_focus_l1_l2(exe, "");
        let d = dm.current_domain();
        assert_ne!(
            d & DOMAIN_TERMINAL,
            0,
            "Terminal executable '{exe}' must be recognized as DOMAIN_TERMINAL"
        );
        assert_ne!(
            d & DOMAIN_PROGRAMMING,
            0,
            "Terminal executable '{exe}' must include DOMAIN_PROGRAMMING"
        );
    }

    // L2 window title classification for terminals
    dm.update_focus_l1_l2("explorer.exe", "Administrator: Windows PowerShell");
    assert_ne!(dm.current_domain() & DOMAIN_TERMINAL, 0);

    dm.update_focus_l1_l2("explorer.exe", "Command Prompt - ping google.com");
    assert_ne!(dm.current_domain() & DOMAIN_TERMINAL, 0);

    dm.update_focus_l1_l2("explorer.exe", "bash - /home/user/project");
    assert_ne!(dm.current_domain() & DOMAIN_TERMINAL, 0);
}

#[test]
fn test_adversarial_cli_cases() {
    // 1. Hyphen followed by Thai text (e.g. bullet points or lists) must NOT be classified as CLI flags
    let thai_bullets = ["-สวัสดี", "-ทดสอบ", "-การทำงาน", "-ข้อที่1"];
    for item in thai_bullets {
        assert!(
            !is_cli_syntax_token(item),
            "Thai bullet '{item}' must NOT be treated as a CLI flag"
        );
    }

    // 2. Commit message contents (Thai inside quotes) must NOT be CLI syntax tokens
    let commit_messages = ["งานใหม่", "แก้ไขบั๊ก", "อัปเดตระบบ", "เพิ่มฟีเจอร์"];
    for msg in commit_messages {
        assert!(
            !is_cli_syntax_token(msg),
            "Thai commit message content '{msg}' must NOT be treated as CLI syntax"
        );
    }

    // 3. Complex chained CLI commands
    let complex_cli = [
        "npm run build && git commit -m 'release' && git push",
        "cat file.log | grep -i 'error' | wc -l > errors.txt",
        "docker exec -it my-container /bin/sh"
    ];
    for cmd in complex_cli {
        for part in cmd.split_whitespace() {
            // Words like 'run', 'build', 'commit', 'grep', 'exec', flags, operators must be protected
            if is_cli_syntax_token(part) {
                let decoder = DualHypothesisDecoder::new();
                let bias = LanguageBias::default();
                let action = decoder.evaluate(part, false, bias, DOMAIN_PROGRAMMING);
                assert_eq!(action, DecodeAction::KeepAsIs, "Token '{part}' must be kept as-is");
            }
        }
    }
}
