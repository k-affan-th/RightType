use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use righttype::domain::{
    DomainManager, DOMAIN_CHAT, DOMAIN_GENERAL, DOMAIN_PROGRAMMING, DOMAIN_STATISTICS,
};

#[test]
fn test_initial_domain_is_general() {
    let manager = DomainManager::new();
    assert_eq!(manager.current_domain(), DOMAIN_GENERAL);
}

#[test]
fn test_l1_process_classification() {
    let manager = DomainManager::new();

    // Programming IDEs / editors
    let programming_procs = [
        "code.exe",
        "windsurf.exe",
        "cursor.exe",
        "trae.exe",
        "antigravity.exe",
        "idea64.exe",
        "Code.EXE",
        "C:\\Users\\dev\\AppData\\Local\\Programs\\cursor\\Cursor.exe",
    ];

    for proc in programming_procs {
        manager.update_focus_l1_l2(proc, "Untitled");
        assert_eq!(
            manager.current_domain() & DOMAIN_PROGRAMMING,
            DOMAIN_PROGRAMMING,
            "Failed for process {}",
            proc
        );
    }

    // Chat apps
    let chat_procs = [
        "line.exe",
        "discord.exe",
        "slack.exe",
        "telegram.exe",
        "Discord.EXE",
        "C:\\Program Files\\Slack\\slack.exe",
    ];

    for proc in chat_procs {
        manager.update_focus_l1_l2(proc, "Chat Window");
        assert_eq!(
            manager.current_domain() & DOMAIN_CHAT,
            DOMAIN_CHAT,
            "Failed for process {}",
            proc
        );
    }

    // Unmatched process falls back to DOMAIN_GENERAL
    manager.update_focus_l1_l2("notepad.exe", "Notes");
    assert_eq!(manager.current_domain(), DOMAIN_GENERAL);

    manager.update_focus_l1_l2("chrome.exe", "New Tab - Google Chrome");
    assert_eq!(manager.current_domain(), DOMAIN_GENERAL);
}

#[test]
fn test_l2_window_title_classification() {
    let manager = DomainManager::new();

    // Programming title patterns
    let prog_titles = [
        "main.rs - RightType",
        "script.py - Visual Studio Code",
        "app.ts - Editor",
        "index.js",
        "Pull Request #123 · GitHub",
        "Project Issues · GitLab",
        "Visual Studio Code - Workspace",
    ];

    for title in prog_titles {
        manager.update_focus_l1_l2("notepad.exe", title);
        assert_eq!(
            manager.current_domain() & DOMAIN_PROGRAMMING,
            DOMAIN_PROGRAMMING,
            "Failed for title {}",
            title
        );
    }

    // Non-programming extension safeguard: .rss is not .rs
    manager.update_focus_l1_l2("notepad.exe", "feeds.rss - Reader");
    assert_eq!(
        manager.current_domain() & DOMAIN_PROGRAMMING,
        0,
        "feeds.rss should not trigger DOMAIN_PROGRAMMING"
    );

    // Statistics title patterns
    let stats_titles = [
        "RStudio - Project 1",
        "IBM SPSS Statistics Data Editor",
        "Stata/MP 18.0",
        "JASP - Untitled",
        "GraphPad Prism 10",
        "Two-Way ANOVA Results",
    ];

    for title in stats_titles {
        manager.update_focus_l1_l2("explorer.exe", title);
        assert_eq!(
            manager.current_domain() & DOMAIN_STATISTICS,
            DOMAIN_STATISTICS,
            "Failed for title {}",
            title
        );
    }
}

#[test]
fn test_combined_l1_l2_bitmask() {
    let manager = DomainManager::new();

    // code.exe (PROGRAMMING) + ANOVA in title (STATISTICS)
    manager.update_focus_l1_l2("code.exe", "anova_regression.py - Visual Studio Code");
    let domain = manager.current_domain();
    assert_eq!(domain & DOMAIN_PROGRAMMING, DOMAIN_PROGRAMMING);
    assert_eq!(domain & DOMAIN_STATISTICS, DOMAIN_STATISTICS);

    // discord.exe (CHAT) + main.rs in title (PROGRAMMING)
    manager.update_focus_l1_l2("discord.exe", "Viewing snippet: main.rs");
    let domain = manager.current_domain();
    assert_eq!(domain & DOMAIN_CHAT, DOMAIN_CHAT);
    assert_eq!(domain & DOMAIN_PROGRAMMING, DOMAIN_PROGRAMMING);
}

#[test]
fn test_l3_idle_context_anti_overfitting_single_word() {
    let manager = DomainManager::new();
    manager.update_focus_l1_l2("notepad.exe", "Document - Notepad");
    assert_eq!(manager.current_domain(), DOMAIN_GENERAL);

    // Anti-overfitting invariant: "นั่งทำ ANOVA จนหกโมงเย็น"
    // ANOVA appears as an isolated single word with no statistical co-occurrence.
    // It must NOT trigger DOMAIN_STATISTICS.
    manager.update_idle_context_l3("นั่งทำ ANOVA จนหกโมงเย็น");
    assert_eq!(
        manager.current_domain(),
        DOMAIN_GENERAL,
        "Isolated ANOVA must NOT trigger DOMAIN_STATISTICS"
    );

    // Single isolated hypothesis without statistical context
    manager.update_idle_context_l3("We discussed the working hypothesis for tomorrow.");
    assert_eq!(
        manager.current_domain(),
        DOMAIN_GENERAL,
        "Isolated hypothesis must NOT trigger DOMAIN_STATISTICS"
    );

    // Single isolated "def" as casual slang
    manager.update_idle_context_l3("That was def an interesting movie");
    assert_eq!(
        manager.current_domain(),
        DOMAIN_GENERAL,
        "Slang 'def' must NOT trigger DOMAIN_PROGRAMMING"
    );

    // Single isolated "fn" as hardware key
    manager.update_idle_context_l3("Press the fn key together with F1");
    assert_eq!(
        manager.current_domain(),
        DOMAIN_GENERAL,
        "Key 'fn' must NOT trigger DOMAIN_PROGRAMMING"
    );
}

#[test]
fn test_l3_idle_context_distant_keywords_guard() {
    let manager = DomainManager::new();
    manager.update_focus_l1_l2("notepad.exe", "Notes");

    // Distant keywords separated by 300+ characters of prose must NOT trigger co-occurrence
    let distant_text = format!(
        "We ran an ANOVA test in 2018. {} In conclusion, the hypothesis was debated.",
        "A".repeat(400)
    );
    manager.update_idle_context_l3(&distant_text);
    assert_eq!(
        manager.current_domain(),
        DOMAIN_GENERAL,
        "Distant keywords must not trigger co-occurrence"
    );
}

#[test]
fn test_l3_idle_context_co_occurrence_signals() {
    let manager = DomainManager::new();
    manager.update_focus_l1_l2("notepad.exe", "Notes");

    // Statistical co-occurrence: ANOVA with p-value
    manager.update_idle_context_l3("ANOVA analysis showed p-value < 0.05 across groups");
    assert_eq!(
        manager.current_domain() & DOMAIN_STATISTICS,
        DOMAIN_STATISTICS,
        "ANOVA + p-value should trigger DOMAIN_STATISTICS"
    );

    // Statistical co-occurrence: hypothesis with F-statistic
    manager.update_idle_context_l3("Testing the null hypothesis yielded F-statistic = 14.2");
    assert_eq!(
        manager.current_domain() & DOMAIN_STATISTICS,
        DOMAIN_STATISTICS,
        "hypothesis + F-statistic should trigger DOMAIN_STATISTICS"
    );

    // Programming co-occurrence: Rust function definition
    manager.update_idle_context_l3("fn calculate_hash(key: &str) -> u64 { 0 }");
    assert_eq!(
        manager.current_domain() & DOMAIN_PROGRAMMING,
        DOMAIN_PROGRAMMING,
        "fn definition should trigger DOMAIN_PROGRAMMING"
    );

    // Programming co-occurrence: std:: namespace usage
    manager.update_idle_context_l3("let map = std::collections::HashMap::new();");
    assert_eq!(
        manager.current_domain() & DOMAIN_PROGRAMMING,
        DOMAIN_PROGRAMMING,
        "std:: usage should trigger DOMAIN_PROGRAMMING"
    );

    // Programming co-occurrence: Python def + return
    manager.update_idle_context_l3("def get_count(items):\n    return len(items)");
    assert_eq!(
        manager.current_domain() & DOMAIN_PROGRAMMING,
        DOMAIN_PROGRAMMING,
        "def + return should trigger DOMAIN_PROGRAMMING"
    );
}

#[test]
fn test_l3_idle_context_reverts_on_general_text() {
    let manager = DomainManager::new();
    manager.update_focus_l1_l2("notepad.exe", "Notes");

    // Trigger statistics via co-occurrence
    manager.update_idle_context_l3("ANOVA analysis with p-value < 0.01");
    assert_eq!(manager.current_domain() & DOMAIN_STATISTICS, DOMAIN_STATISTICS);

    // Now text changes to regular prose
    manager.update_idle_context_l3("Just typing a regular shopping list: milk, eggs, bread.");
    assert_eq!(
        manager.current_domain(),
        DOMAIN_GENERAL,
        "Idle context without domain signals should revert to focus domain"
    );
}

#[test]
fn test_focus_change_resets_idle_context() {
    let manager = DomainManager::new();
    manager.update_focus_l1_l2("notepad.exe", "Notes");

    manager.update_idle_context_l3("ANOVA analysis with p-value < 0.01");
    assert_eq!(manager.current_domain() & DOMAIN_STATISTICS, DOMAIN_STATISTICS);

    // User switches to Chrome
    manager.update_focus_l1_l2("chrome.exe", "Search - Google");
    assert_eq!(
        manager.current_domain(),
        DOMAIN_GENERAL,
        "Focus change must reset idle context"
    );
}

#[test]
fn test_current_domain_read_latency() {
    let manager = DomainManager::new();
    manager.update_focus_l1_l2("code.exe", "main.rs");

    let iterations = 2_000_000;
    let start = Instant::now();
    let mut sum = 0u64;
    for _ in 0..iterations {
        sum = sum.wrapping_add(manager.current_domain() as u64);
    }
    let elapsed = start.elapsed();
    let nanos_per_op = elapsed.as_nanos() as f64 / iterations as f64;
    println!("current_domain() latency: {:.2} ns/op (sum={})", nanos_per_op, sum);

    // Invariant: read latency <= 10 ns in release (target <= 5 ns).
    // In unoptimized debug test builds, allow up to 25 ns for debug frame / loop overhead.
    let max_allowed = if cfg!(debug_assertions) { 25.0 } else { 10.0 };
    assert!(
        nanos_per_op < max_allowed,
        "current_domain latency ({:.2} ns) exceeded limit ({:.2} ns)",
        nanos_per_op,
        max_allowed
    );
}

#[test]
fn test_domain_manager_multithreaded_concurrency() {
    let manager = Arc::new(DomainManager::new());
    let stop = Arc::new(AtomicBool::new(false));

    // Reader thread (mimicking low-level keyboard hook callback)
    let m_read = Arc::clone(&manager);
    let s_read = Arc::clone(&stop);
    let reader = thread::spawn(move || {
        let mut reads = 0u64;
        while !s_read.load(Ordering::Relaxed) {
            let domain = m_read.current_domain();
            assert!(
                domain == DOMAIN_GENERAL
                    || domain == DOMAIN_PROGRAMMING
                    || domain == DOMAIN_STATISTICS
                    || domain == DOMAIN_CHAT
                    || (domain & (DOMAIN_PROGRAMMING | DOMAIN_STATISTICS)) != 0
                    || (domain & (DOMAIN_CHAT | DOMAIN_PROGRAMMING)) != 0
            );
            reads += 1;
        }
        reads
    });

    // Writer thread 1: Focus changes (L1/L2)
    let m_focus = Arc::clone(&manager);
    let s_focus = Arc::clone(&stop);
    let writer_focus = thread::spawn(move || {
        let apps = [
            ("code.exe", "main.rs"),
            ("discord.exe", "General"),
            ("notepad.exe", "Untitled"),
            ("chrome.exe", "GitHub"),
        ];
        let mut idx = 0;
        while !s_focus.load(Ordering::Relaxed) {
            let (proc, title) = apps[idx % apps.len()];
            m_focus.update_focus_l1_l2(proc, title);
            idx += 1;
            thread::yield_now();
        }
    });

    // Writer thread 2: Idle context worker (L3)
    let m_idle = Arc::clone(&manager);
    let s_idle = Arc::clone(&stop);
    let writer_idle = thread::spawn(move || {
        let snippets = [
            "fn compute() -> bool { true }",
            "ANOVA with p-value < 0.05",
            "Just normal text",
        ];
        let mut idx = 0;
        while !s_idle.load(Ordering::Relaxed) {
            let snip = snippets[idx % snippets.len()];
            m_idle.update_idle_context_l3(snip);
            idx += 1;
            thread::yield_now();
        }
    });

    thread::sleep(std::time::Duration::from_millis(50));
    stop.store(true, Ordering::Relaxed);

    let reads = reader.join().unwrap();
    writer_focus.join().unwrap();
    writer_idle.join().unwrap();

    assert!(reads > 0, "Reader thread should have performed millions of reads");
}
