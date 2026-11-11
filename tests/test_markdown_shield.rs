use righttype::code::{is_markdown_syntax_token, LexicalState, LexicalTracker};
use righttype::decoder::{DecodeAction, DualHypothesisDecoder};
use righttype::domain::DOMAIN_GENERAL;
use righttype::momentum::LanguageBias;

#[test]
fn test_markdown_headers() {
    let headers = ["#", "##", "###", "####", "#####", "######"];
    for h in headers {
        assert!(
            is_markdown_syntax_token(h),
            "Header token '{h}' must be recognized as markdown syntax"
        );
    }

    // Header tokens must be preserved by decoder
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    for h in headers {
        let action = decoder.evaluate(h, true, bias, DOMAIN_GENERAL);
        assert_eq!(
            action,
            DecodeAction::KeepAsIs,
            "Header token '{h}' must be kept as-is"
        );
    }

    // Header content words are NOT syntax tokens
    assert!(!is_markdown_syntax_token("Header"));
    assert!(!is_markdown_syntax_token("หัวข้อ"));

    // LexicalTracker: "# Header"
    let mut tracker = LexicalTracker::new();
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());

    // Type "# "
    tracker.observe_char('#');
    tracker.observe_char(' ');
    assert!(
        tracker.is_prose(),
        "Subsequent text after '# ' must be prose"
    );

    // Typing header text
    for c in "Header".chars() {
        tracker.observe_char(c);
        assert!(tracker.is_prose());
    }

    // Newline ends header prose
    tracker.observe_char('\n');
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());

    // LexicalTracker: "## หัวข้อ"
    tracker.observe_char('#');
    tracker.observe_char('#');
    tracker.observe_char(' ');
    assert!(
        tracker.is_prose(),
        "Subsequent text after '## ' must be prose"
    );
    for c in "หัวข้อ".chars() {
        tracker.observe_char(c);
        assert!(tracker.is_prose());
    }

    tracker.observe_char('\n');
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());
}

#[test]
fn test_markdown_task_items_and_bullets() {
    let task_tokens = [
        "- [ ]", "- [x]", "- [X]",
        "-[ ]", "-[x]", "-[X]",
        "[ ]", "[x]", "[X]",
        "-", "*", "+",
    ];
    for token in task_tokens {
        assert!(
            is_markdown_syntax_token(token),
            "Task / bullet token '{token}' must be recognized as markdown syntax"
        );
    }

    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    for token in task_tokens {
        let action = decoder.evaluate(token, true, bias, DOMAIN_GENERAL);
        assert_eq!(
            action,
            DecodeAction::KeepAsIs,
            "Task token '{token}' must be kept as-is"
        );
    }

    // Task content is not syntax
    assert!(!is_markdown_syntax_token("งานที่ต้องทำ"));
    assert!(!is_markdown_syntax_token("เสร็จแล้ว"));

    // LexicalTracker: "- [ ] งานที่ต้องทำ"
    let mut tracker = LexicalTracker::new();
    for c in "- [ ] ".chars() {
        tracker.observe_char(c);
    }
    assert!(
        tracker.is_prose(),
        "Subsequent text after '- [ ] ' must be prose"
    );
    for c in "งานที่ต้องทำ".chars() {
        tracker.observe_char(c);
        assert!(tracker.is_prose());
    }

    tracker.observe_char('\n');
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());

    // LexicalTracker: "- [x] เสร็จแล้ว"
    for c in "- [x] ".chars() {
        tracker.observe_char(c);
    }
    assert!(
        tracker.is_prose(),
        "Subsequent text after '- [x] ' must be prose"
    );
    for c in "เสร็จแล้ว".chars() {
        tracker.observe_char(c);
        assert!(tracker.is_prose());
    }

    tracker.observe_char('\n');
    assert_eq!(tracker.state(), LexicalState::Code);

    // Bullet items: "- ", "* ", "+ "
    for bullet_prefix in ["- ", "* ", "+ "] {
        let mut t = LexicalTracker::new();
        for c in bullet_prefix.chars() {
            t.observe_char(c);
        }
        assert!(
            t.is_prose(),
            "Bullet list '{bullet_prefix}' must mark subsequent text as prose"
        );
        for c in "รายการ".chars() {
            t.observe_char(c);
            assert!(t.is_prose());
        }
    }
}

#[test]
fn test_markdown_blockquotes() {
    let quote_tokens = [">", ">>", ">>>"];
    for q in quote_tokens {
        assert!(
            is_markdown_syntax_token(q),
            "Blockquote token '{q}' must be recognized as markdown syntax"
        );
    }

    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    for q in quote_tokens {
        let action = decoder.evaluate(q, true, bias, DOMAIN_GENERAL);
        assert_eq!(
            action,
            DecodeAction::KeepAsIs,
            "Quote token '{q}' must be kept as-is"
        );
    }

    assert!(!is_markdown_syntax_token("คำคม"));

    // LexicalTracker: "> คำคม"
    let mut tracker = LexicalTracker::new();
    for c in "> ".chars() {
        tracker.observe_char(c);
    }
    assert!(
        tracker.is_prose(),
        "Subsequent text after '> ' must be prose"
    );
    for c in "คำคม".chars() {
        tracker.observe_char(c);
        assert!(tracker.is_prose());
    }

    tracker.observe_char('\n');
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());

    // Nested blockquote: ">> คำคมลึก"
    for c in ">> ".chars() {
        tracker.observe_char(c);
    }
    assert!(tracker.is_prose());
    for c in "คำคมลึก".chars() {
        tracker.observe_char(c);
        assert!(tracker.is_prose());
    }
}

#[test]
fn test_markdown_links() {
    let link_tokens = [
        "https://example.com",
        "http://example.com/api/v1",
        "ftp://files.org",
        "[ข้อความ](https://example.com)",
        "[", "]", "()",
    ];
    for tok in link_tokens {
        assert!(
            is_markdown_syntax_token(tok),
            "Link token '{tok}' must be recognized as markdown syntax"
        );
    }

    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    assert_eq!(
        decoder.evaluate("https://example.com", true, bias, DOMAIN_GENERAL),
        DecodeAction::KeepAsIs
    );

    assert!(!is_markdown_syntax_token("ข้อความ"));

    // LexicalTracker: "[ข้อความ](https://example.com)"
    // Link text inside [...] must be prose; URL inside (...) must be syntax (!is_prose).
    let mut tracker = LexicalTracker::new();

    // 1. Enter link text '['
    tracker.observe_char('[');
    assert!(
        tracker.is_prose(),
        "Inside link text '[' must be prose"
    );

    // 2. Type link text "ข้อความ"
    for c in "ข้อความ".chars() {
        tracker.observe_char(c);
        assert!(tracker.is_prose(), "Link text characters must be prose");
    }

    // 3. Close link text ']'
    tracker.observe_char(']');

    // 4. Enter URL '('
    tracker.observe_char('(');
    assert!(
        !tracker.is_prose(),
        "Inside URL '(' must be syntax, not prose"
    );

    // 5. Type URL "https://example.com"
    for c in "https://example.com".chars() {
        tracker.observe_char(c);
        assert!(
            !tracker.is_prose(),
            "URL characters '{c}' must remain syntax (not prose)"
        );
    }

    // 6. Close URL ')'
    tracker.observe_char(')');
    assert_eq!(tracker.state(), LexicalState::Code);
    assert!(!tracker.is_prose());
}

#[test]
fn test_markdown_frontmatter() {
    assert!(is_markdown_syntax_token("---"));
    assert!(is_markdown_syntax_token("***"));
    assert!(is_markdown_syntax_token("___"));

    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    assert_eq!(
        decoder.evaluate("---", true, bias, DOMAIN_GENERAL),
        DecodeAction::KeepAsIs
    );

    // Frontmatter '---' at line start
    let mut tracker = LexicalTracker::new();
    tracker.observe_char('-');
    tracker.observe_char('-');
    tracker.observe_char('-');
    assert_eq!(
        tracker.state(),
        LexicalState::Frontmatter,
        "'---' at line start must transition to Frontmatter state"
    );

    // Inside frontmatter across newlines
    tracker.observe_char('\n');
    assert_eq!(tracker.state(), LexicalState::Frontmatter);
    for c in "title: Document\n".chars() {
        tracker.observe_char(c);
    }
    assert_eq!(tracker.state(), LexicalState::Frontmatter);

    // Closing '---' ends frontmatter
    tracker.observe_char('-');
    tracker.observe_char('-');
    tracker.observe_char('-');
    tracker.observe_char('\n');
    assert_eq!(
        tracker.state(),
        LexicalState::Code,
        "Closing '---' must exit Frontmatter back to Code"
    );
}

#[test]
fn test_markdown_adversarial_code_cases() {
    let mut tracker = LexicalTracker::new();

    // 1. Array index in code: "arr[0]" should not trigger link text prose
    for c in "arr".chars() {
        tracker.observe_char(c);
    }
    tracker.observe_char('[');
    assert!(
        !tracker.is_prose(),
        "Array indexing 'arr[' in code must NOT be treated as link text prose"
    );

    // 2. Comparison operator in code: "x > 5" should not trigger blockquote
    tracker.reset();
    for c in "x > 5".chars() {
        tracker.observe_char(c);
    }
    assert!(
        !tracker.is_prose(),
        "Comparison 'x > 5' must NOT trigger blockquote prose"
    );

    // 3. Thai bullet without space "-สวัสดี" must NOT be markdown syntax token
    assert!(!is_markdown_syntax_token("-สวัสดี"));
}

#[test]
fn test_markdown_mid_line_backspace_preserves_prose() {
    let mut tracker = LexicalTracker::new();

    // 1. Markdown header with mid-line backspace: "# Header"
    for c in "# Header".chars() {
        tracker.observe_char(c);
    }
    assert_eq!(tracker.state(), LexicalState::MarkdownHeader);
    assert!(tracker.is_prose());

    // User typos and presses Backspace twice mid-line
    tracker.observe_backspace();
    tracker.observe_backspace();
    assert_eq!(
        tracker.state(),
        LexicalState::MarkdownHeader,
        "Mid-line backspace must NOT reset header state to Code"
    );
    assert!(
        tracker.is_prose(),
        "Mid-line backspace must preserve is_prose() == true"
    );

    // Types corrected text
    for c in "prose".chars() {
        tracker.observe_char(c);
    }
    assert!(tracker.is_prose());

    // 2. Line comment with mid-line backspace: "// comment"
    tracker.reset();
    for c in "// comment".chars() {
        tracker.observe_char(c);
    }
    assert_eq!(tracker.state(), LexicalState::LineComment);
    assert!(tracker.is_prose());
    tracker.observe_backspace();
    assert_eq!(
        tracker.state(),
        LexicalState::LineComment,
        "Mid-line backspace must NOT reset line comment state to Code"
    );
    assert!(tracker.is_prose());

    // 3. Task item with mid-line backspace: "- [ ] task"
    tracker.reset();
    for c in "- [ ] task".chars() {
        tracker.observe_char(c);
    }
    assert_eq!(tracker.state(), LexicalState::MarkdownTask);
    assert!(tracker.is_prose());
    tracker.observe_backspace();
    assert_eq!(tracker.state(), LexicalState::MarkdownTask);
    assert!(tracker.is_prose());

    // 4. Blockquote with mid-line backspace: "> quote"
    tracker.reset();
    for c in "> quote".chars() {
        tracker.observe_char(c);
    }
    assert_eq!(tracker.state(), LexicalState::MarkdownBlockquote);
    assert!(tracker.is_prose());
    tracker.observe_backspace();
    assert_eq!(tracker.state(), LexicalState::MarkdownBlockquote);
    assert!(tracker.is_prose());

    // 5. Line-start backspace correctly undoes prefix when at line start:
    tracker.reset();
    tracker.observe_char('#');
    assert_eq!(tracker.state(), LexicalState::LineComment);
    tracker.observe_backspace();
    assert_eq!(
        tracker.state(),
        LexicalState::Code,
        "Deleting prefix '#' at line start must reset state to Code"
    );
}
