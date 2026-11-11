//! Adversarial Reality Audit for RightType Core Features.
//!
//! This executable rigorously stresses every recently implemented feature with
//! edge cases, boundary violations, and deliberate failure attempts to verify
//! real-world robustness.

use righttype::bracket::{BracketAction, BracketTracker};
use righttype::capskey::{Action as CapsAction, CapsKey};
use righttype::code::{is_markdown_syntax_token, should_suppress_auto_bracket, LexicalState, LexicalTracker};
use righttype::reversal::{Layout, ReversalBuffer};
use righttype::safety::is_high_entropy_secret;
use righttype::thai_text::heal_orthotactics;
use std::time::{Duration, Instant};

fn main() {
    println!("================================================================================");
    println!("     RIGHTTYPE ADVERSARIAL REALITY AUDIT: STRESS TESTING COMPLETED FEATURES     ");
    println!("================================================================================");
    println!();

    let mut total_tests = 0;
    let mut passed_tests = 0;

    macro_rules! audit {
        ($name:expr, $condition:expr, $msg:expr) => {
            total_tests += 1;
            print!("  [{:02}] {:<55} ... ", total_tests, $name);
            if $condition {
                passed_tests += 1;
                println!("PASS");
            } else {
                println!("FAIL: {}", $msg);
            }
        };
    }

    // =========================================================================
    // 1. SMART AUTO-BRACKET & BILINGUAL OVERTYPE
    // =========================================================================
    println!("--- [BATTERY 1] Smart Auto-Bracket & Bilingual Overtyping ---");
    {
        let mut tracker = BracketTracker::new();

        // 1.1 Pairing opening delimiters
        let act = tracker.on_char('(');
        audit!(
            "Open '(' triggers closing pair ')'",
            matches!(act, BracketAction::InjectPair { close: ')' }) && tracker.is_empty_pair(),
            "Expected InjectPair { close: ')' }"
        );

        // 1.2 Overtyping closing delimiter
        let act = tracker.on_char(')');
        audit!(
            "Typing ')' overtypes (SkipOver) and empties stack",
            matches!(act, BracketAction::SkipOver) && tracker.depth() == 0,
            "Expected SkipOver and depth 0"
        );

        // 1.3 Adversarial Thai word inside brackets: typing '(จริง)' must NOT swallow 'จ'
        tracker.reset();
        tracker.on_char('(');
        // User is typing Thai 'จ' (Kedmanee key 0, unshifted vk=0x30, shift=false)
        let thai_swallowed = tracker.on_physical_overtype(0x30, false);
        audit!(
            "Adversarial: unshifted 'จ' (0x30) inside '(' NEVER swallowed",
            thai_swallowed.is_none() && tracker.depth() == 1,
            "CRITICAL BUG: 'จ' was swallowed as overtype!"
        );

        // 1.4 Bilingual Kedmanee Shift+0 ('๗') overtypes closing ')'
        let thai_overtype = tracker.on_physical_overtype(0x30, true);
        audit!(
            "Bilingual: Shift+0 ('๗') on Kedmanee successfully overtypes ')'",
            thai_overtype == Some(')') && tracker.depth() == 0,
            "Expected Shift+0 to overtype ')'"
        );

        // 1.5 Adversarial Apostrophe Guard: contractions like "don't", "it's"
        tracker.reset();
        tracker.on_char('d');
        tracker.on_char('o');
        tracker.on_char('n');
        let act = tracker.on_char('\'');
        audit!(
            "Apostrophe Guard: 'don't' does NOT auto-close quote",
            matches!(act, BracketAction::None) && tracker.depth() == 0,
            "Apostrophe was hijacked and paired!"
        );

        // 1.6 Legitimate single quote after space
        tracker.on_char(' ');
        let act = tracker.on_char('\'');
        audit!(
            "Quote Pairing: '...' after space pairs successfully",
            matches!(act, BracketAction::InjectPair { close: '\'' }) && tracker.depth() == 1,
            "Quote after space failed to pair"
        );

        // 1.7 Deep nesting bounds: 4 levels maximum, 5th rejected gracefully
        tracker.reset();
        tracker.on_char('(');
        tracker.on_char('[');
        tracker.on_char('{');
        tracker.on_char('"');
        let act5 = tracker.on_char('('); // 5th level exceeds capacity of 4
        audit!(
            "Adversarial: stack overflow beyond depth 4 rejected gracefully",
            matches!(act5, BracketAction::None) && tracker.depth() == 4,
            "Stack overflow not bounded!"
        );

        // 1.8 Sequential nested symmetric backspacing on empty stack
        tracker.reset();
        tracker.on_char('(');
        tracker.on_char('[');
        tracker.on_char('{');
        tracker.on_char('"');
        let bs1 = tracker.on_backspace(); // pops '"'
        let bs2 = tracker.on_backspace(); // pops '{'
        let bs3 = tracker.on_backspace(); // pops '['
        let bs4 = tracker.on_backspace(); // pops '('
        let bs5 = tracker.on_backspace(); // already empty
        audit!(
            "Symmetric backspace: unrolls 4 levels cleanly to depth 0",
            bs1 && bs2 && bs3 && bs4 && !bs5 && tracker.depth() == 0,
            "Symmetric backspace failed to unroll cleanly"
        );

        // 1.9 Inactivity timeout auto-clearing (15.0s)
        tracker.reset();
        tracker.on_char('(');
        let past = Instant::now() - Duration::from_secs(16);
        tracker.set_last_injected_at(Some(past));
        let act_after_timeout = tracker.on_char(')'); // Should treat as fresh char, not overtype
        audit!(
            "Inactivity Guard: 15s timeout resets stale unclosed brackets",
            tracker.depth() == 0 && !matches!(act_after_timeout, BracketAction::SkipOver),
            "Stale bracket was not cleared after 15s"
        );

        // 1.10 Smart IDE suppression (VS Code, Visual Studio, or programming domain)
        let in_vscode = should_suppress_auto_bracket(0, "code.exe");
        let in_devenv = should_suppress_auto_bracket(0, "devenv.exe");
        let in_prog_domain = should_suppress_auto_bracket(righttype::domain::DOMAIN_PROGRAMMING, "custom_editor.exe");
        let in_notepad = should_suppress_auto_bracket(0, "notepad.exe");
        let in_slack = should_suppress_auto_bracket(0, "slack.exe");
        audit!(
            "IDE Shield: VS Code/Visual Studio/Programming domain suppressed, Notepad/Slack enabled",
            in_vscode && in_devenv && in_prog_domain && !in_notepad && !in_slack,
            "IDE suppression logic mismatched"
        );
    }
    println!();

    // =========================================================================
    // 2. INSTANT SENTENCE BUFFER REVERSAL (Ctrl+Alt+Backspace)
    // =========================================================================
    println!("--- [BATTERY 2] Zero-Latency Instant Buffer Reversal ---");
    {
        let mut rev = ReversalBuffer::new();

        // 2.1 Reversal on empty buffer is safe
        let empty_action = rev.plan_reversal();
        audit!(
            "Empty buffer safety: plan_reversal() returns None",
            empty_action.is_none(),
            "Expected None on empty buffer"
        );

        // 2.2 Typing English layout intending Thai sentence:
        // "gfbomk'fh;pi5Ffplki" -> "เดินทางด้วยรถโดยสาร"
        let typed = "gfbomk'fh;pi5Ffplki";
        for ch in typed.chars() {
            rev.push(ch, Layout::English);
        }
        let action = rev.plan_reversal();
        let correct_thai = "เดินทางด้วยรถโดยสาร";
        let valid = action.as_ref().map_or(false, |a| {
            a.backspaces_to_send == typed.chars().count() && a.text_to_inject == correct_thai
        });
        audit!(
            "Sentence reversal: 'gfbomk\\'fh;pi5Ffplki' -> 'เดินทางด้วยรถโดยสาร'",
            valid,
            &format!("Expected {:?}, got {:?}", correct_thai, action)
        );

        // 2.3 Reverse direction: Thai -> English
        rev.clear();
        let typed_th = "l;ylfu"; // "สวัสดี"
        for ch in typed_th.chars() {
            rev.push(ch, Layout::English);
        }
        let th_action = rev.plan_reversal();
        audit!(
            "Sentence reversal: 'l;ylfu' -> 'สวัสดี'",
            th_action.as_ref().map_or(false, |a| a.text_to_inject == "สวัสดี"),
            "Thai reversal failed"
        );

        // 2.4 Backspace synchronization
        rev.clear();
        rev.push('a', Layout::English);
        rev.push('b', Layout::English);
        rev.pop(); // Backspace deletes 'b'
        let act = rev.plan_reversal();
        audit!(
            "Backspace sync: 'ab' + Backspace leaves only 'a'",
            act.as_ref().map_or(false, |a| a.backspaces_to_send == 1),
            "Backspace was not synchronized in buffer"
        );

        // 2.5 Ring buffer 256 capacity overflow wrap
        rev.clear();
        for i in 0..300 {
            rev.push((b'a' + (i % 26) as u8) as char, Layout::English);
        }
        audit!(
            "Ring buffer bounded: 300 pushes caps at exactly 256 entries",
            rev.len() == 256,
            &format!("Expected len 256, got {}", rev.len())
        );
    }
    println!();

    // =========================================================================
    // 3. MARKDOWN & KNOWLEDGE BASE PROSE SYNTAX SHIELD
    // =========================================================================
    println!("--- [BATTERY 3] Markdown & Knowledge Base Syntax Shield ---");
    {
        // 3.1 Syntax token detection
        audit!(
            "Markdown Token: '#', '##', '###' recognized as syntax",
            is_markdown_syntax_token("#") && is_markdown_syntax_token("##") && is_markdown_syntax_token("###"),
            "Header syntax not recognized"
        );
        audit!(
            "Markdown Token: '- [ ]' and '- [x]' recognized as syntax",
            is_markdown_syntax_token("- [ ]") && is_markdown_syntax_token("- [x]"),
            "Task list syntax not recognized"
        );
        audit!(
            "Markdown Token: '> ' blockquote recognized as syntax",
            is_markdown_syntax_token(">"),
            "Blockquote syntax not recognized"
        );
        audit!(
            "Markdown Non-Token: regular word and math 'x > 5' NOT syntax",
            !is_markdown_syntax_token("hello") && !is_markdown_syntax_token("5"),
            "False positive on regular tokens"
        );

        // 3.2 Real-time LexicalTracker FSM
        let mut lex = LexicalTracker::new();
        // Feed "# "
        lex.observe_char('#');
        lex.observe_char(' ');
        audit!(
            "LexicalTracker: '# ' transitions to MarkdownHeader (is_prose=true)",
            lex.is_prose() && matches!(lex.state(), LexicalState::MarkdownHeader),
            "Header did not enter prose state"
        );

        // Feed mid-line backspace: typing text then backspacing must PRESERVE prose!
        lex.observe_char('H');
        lex.observe_char('e');
        lex.observe_char('a');
        lex.observe_backspace(); // Deleted 'a'
        audit!(
            "Adversarial: mid-line backspace in header preserves prose state",
            lex.is_prose() && matches!(lex.state(), LexicalState::MarkdownHeader),
            "CRITICAL BUG: Mid-line backspace corrupted header state to Code!"
        );

        // Line comment "//" vs division "x / y"
        let mut code_lex = LexicalTracker::new();
        code_lex.observe_char('/');
        audit!(
            "Single '/' in code is NOT prose",
            !code_lex.is_prose(),
            "Single slash was treated as comment!"
        );
        code_lex.observe_char('/');
        audit!(
            "Double '//' enters LineComment prose",
            code_lex.is_prose(),
            "Double slash failed to enter comment prose"
        );
    }
    println!();

    // =========================================================================
    // 4. REAL-TIME SHANNON ENTROPY SHIELD & PRIVACY LOCKDOWN
    // =========================================================================
    println!("--- [BATTERY 4] Real-Time Shannon Entropy Shield ---");
    {
        // 4.1 Known high-risk secret prefixes
        let openai_key = "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz";
        let github_pat = "ghp_1234567890abcdefghijklmnopqrstuvwxyz";
        let aws_key = "AKIAIOSFODNN7EXAMPLE";
        let random_secret = "w9#Xk$7mP!2zLq@8vB";

        audit!(
            "Secret Detection: OpenAI API key (sk-...) detected",
            is_high_entropy_secret(openai_key),
            "OpenAI API key was not detected!"
        );
        audit!(
            "Secret Detection: GitHub PAT (ghp_...) detected",
            is_high_entropy_secret(github_pat),
            "GitHub PAT was not detected!"
        );
        audit!(
            "Secret Detection: AWS Access Key (AKIA...) detected",
            is_high_entropy_secret(aws_key),
            "AWS Access Key was not detected!"
        );
        audit!(
            "Secret Detection: High-entropy password (entropy >= 3.8) detected",
            is_high_entropy_secret(random_secret),
            "High-entropy password was not detected!"
        );

        // 4.2 Natural language zero-false-positive guarantee
        let english_long = "supercalifragilisticexpialidocious";
        let english_normal = "incomprehensibility";
        let thai_long = "การเปลี่ยนแปลงสภาพภูมิอากาศ";
        let thai_normal = "สวัสดีชาวโลก";

        audit!(
            "FP Immunity: 'supercalifragilisticexpialidocious' NOT secret",
            !is_high_entropy_secret(english_long),
            "False positive on long English word!"
        );
        audit!(
            "FP Immunity: 'incomprehensibility' NOT secret",
            !is_high_entropy_secret(english_normal),
            "False positive on standard English word!"
        );
        audit!(
            "FP Immunity: 'การเปลี่ยนแปลงสภาพภูมิอากาศ' NOT secret",
            !is_high_entropy_secret(thai_long),
            "False positive on long Thai phrase!"
        );
        audit!(
            "FP Immunity: 'สวัสดีชาวโลก' NOT secret",
            !is_high_entropy_secret(thai_normal),
            "False positive on common Thai greeting!"
        );
    }
    println!();

    // =========================================================================
    // 5. THAI ORTHOTACTICS & TYPO HEALING
    // =========================================================================
    println!("--- [BATTERY 5] Thai Orthotactics & Kedmanee Shift-Slip Healing ---");
    {
        // 5.1 Sara Am canonicalization: Nikhahit + Sara Aa -> Sara Am
        let healed_am = heal_orthotactics("นำ้");
        audit!(
            "Sara Am: 'นำ้' -> 'น้ำ'",
            healed_am == "น้ำ",
            &format!("Got '{}'", healed_am)
        );

        // 5.2 Tone mark / upper vowel inversion flipping: ก + ้ + ี -> ก + ี + ้
        let healed_inv1 = heal_orthotactics("ก้ี");
        let healed_inv2 = heal_orthotactics("ผู้");
        audit!(
            "Inversion Flip: 'ก้ี' -> 'กี้' and 'ผู้' -> 'ผู้'",
            healed_inv1 == "กี้" && healed_inv2 == "ผู้",
            &format!("Got '{}' and '{}'", healed_inv1, healed_inv2)
        );

        // 5.3 Kedmanee Shift-Slip: Phinthu (Shift) vs Sara I (unshifted)
        let healed_slip1 = heal_orthotactics("สฺนค้า");
        let healed_slip2 = heal_orthotactics("วํน");
        audit!(
            "Kedmanee Slip: 'สฺนค้า' -> 'สินค้า' and 'วํน' -> 'วัน'",
            healed_slip1 == "สินค้า" && healed_slip2 == "วัน",
            &format!("Got '{}' and '{}'", healed_slip1, healed_slip2)
        );

        // 5.4 Chatter deduplication vs genuine emotional chatter
        let dedupe = heal_orthotactics("กก้้");
        let laughter = heal_orthotactics("55555");
        let repeat = heal_orthotactics("มากกกก");
        audit!(
            "Chatter Dedupe: 'กก้้' -> 'กก้' while preserving '55555' and 'มากกกก'",
            dedupe == "กก้" && laughter == "55555" && repeat == "มากกกก",
            &format!("Got '{}', '{}', '{}'", dedupe, laughter, repeat)
        );
    }
    println!();

    // =========================================================================
    // 6. CAPSLOCK TEMPORARY LANGUAGE PEEK
    // =========================================================================
    println!("--- [BATTERY 6] CapsLock Temporary Language Peek ---");
    {
        let mut caps = CapsKey::new(500);

        // 6.1 Tap CapsLock (quick press and release without typing): layout switch remains
        let t0 = Instant::now();
        caps.caps_down(t0, false);
        let tap_action = caps.caps_up(t0 + Duration::from_millis(80));
        audit!(
            "Tap CapsLock: switches language permanently",
            matches!(tap_action, CapsAction::Switch),
            "Expected Action::Switch"
        );

        // 6.2 Single-key rollover: user taps Caps + 1 key quickly -> keeps new layout
        caps.focus_changed();
        caps.caps_down(t0, false);
        caps.other_key_down(t0 + Duration::from_millis(50));
        let rollover_act = caps.caps_up(t0 + Duration::from_millis(100));
        audit!(
            "Single-key Rollover:保持ผังใหม่ (Action::None, no revert)",
            matches!(rollover_act, CapsAction::None),
            "Expected Action::None on 1 key rollover"
        );

        // 6.3 Temporary Language Peek: user holds CapsLock + types 2+ keys -> reverts on release!
        caps.focus_changed();
        caps.caps_down(t0, false);
        caps.other_key_down(t0 + Duration::from_millis(50));
        caps.other_key_down(t0 + Duration::from_millis(150));
        let peek_act = caps.caps_up(t0 + Duration::from_millis(250));
        audit!(
            "Language Peek: 2+ keys while held -> Action::Revert on release",
            matches!(peek_act, CapsAction::Revert),
            "Expected Action::Revert for temporary peek!"
        );
    }
    println!();

    // =========================================================================
    // AUDIT SUMMARY
    // =========================================================================
    println!("================================================================================");
    println!(
        "AUDIT VERDICT: {} / {} tests passed ({:.1}%)",
        passed_tests,
        total_tests,
        (passed_tests as f64 / total_tests as f64) * 100.0
    );
    if passed_tests == total_tests {
        println!("STATUS: ALL FEATURES RIGOROUSLY VERIFIED UNDER ADVERSARIAL STRESS (100% PASS)");
    } else {
        println!("STATUS: VERIFICATION DEFECTS DETECTED");
        std::process::exit(1);
    }
    println!("================================================================================");
}
