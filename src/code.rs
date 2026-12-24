//! Code mode: what to fix in a code editor.
//!
//! Code is written in one language at a time. Names, keywords and operators
//! are English; Thai turns up only in comments and string literals. So in a
//! code editor the two directions are judged differently:
//!
//! - **Typed on the Thai keyboard, meant as code** (`ฟหำแ` for `asdf`): code
//!   is English, so the keys are put back as English even when the result is
//!   not a dictionary word — a name rarely is — as long as it has the shape
//!   of a name and the Thai is not Thai words. Not inside a comment or a
//!   string, where Thai is at home. Where RightType cannot tell, it offers
//!   the English as a hint instead.
//! - **Typed on the English keyboard, meant as Thai**: only inside a comment
//!   or a string. In code itself the English stays, whatever it looks like.
//!   When RightType cannot read the line (many editors do not share their
//!   text), it offers the Thai as a hint instead of writing it.
//! - **Names are never touched**: `camelCase`, `snake_case`, `CONSTANT`, and
//!   anything with digits or `_ . :: ->` in it is code by its shape.
//! - **CapsLock is not an accident** here: `MAX_SIZE` is meant.
//!
//! Where the caret is ([`line_is_prose`]) is read from the text before it on
//! the same line: after `//`, `#`, `--`, inside `/* … */`, or inside quotes.

use crate::dict::Dictionary;
use crate::policy::InputLayout;

/// What Code mode does with a word another mode would fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Put it right, as Auto would.
    Fix(String),
    /// Offer it (Tab takes it), as Suggest would.
    Hint(String),
    /// Leave it as typed.
    Leave,
}

/// Decide for one completed word.
///
/// - `word`: the word as typed (Thai characters on the Thai keyboard).
/// - `detected`: what the ordinary detector would put instead, if anything.
/// - `prose`: whether the caret is in a comment or string (`None`: unknown).
pub fn verdict(
    word: &str,
    layout: InputLayout,
    detected: Option<&str>,
    prose: Option<bool>,
    th: &Dictionary,
) -> Verdict {
    match layout {
        InputLayout::ThaiKedmanee => {
            if prose == Some(true) {
                // Thai belongs in a comment: only what the detector is sure of.
                return detected.map_or(Verdict::Leave, |d| Verdict::Fix(d.to_string()));
            }
            if let Some(d) = detected {
                return Verdict::Fix(d.to_string());
            }
            if thai_keys_look_like_code(word, th) {
                let english = crate::layout::th_to_en(word);
                // Not sure it is code (the editor does not share its text):
                // a Thai name in a string is possible, so offer it.
                if prose.is_none() {
                    Verdict::Hint(english)
                } else {
                    Verdict::Fix(english)
                }
            } else {
                Verdict::Leave
            }
        }
        InputLayout::UsQwerty => {
            let Some(d) = detected else {
                return Verdict::Leave;
            };
            if looks_like_identifier(word) {
                return Verdict::Leave;
            }
            match prose {
                Some(true) => Verdict::Fix(d.to_string()),
                Some(false) => Verdict::Leave,
                None => Verdict::Hint(d.to_string()),
            }
        }
    }
}

/// Could Thai `word` be the keys of a name typed on the Thai keyboard (not
/// Thai words, and the English keys have a name's shape)? Only then is the
/// line worth reading.
pub fn thai_keys_look_like_code(word: &str, th: &Dictionary) -> bool {
    let english = crate::layout::th_to_en(word);
    let thai_core = word
        .trim_start_matches(['(', '"'])
        .trim_end_matches(['?', '!', ')', '"']);
    if !thai_core.is_empty()
        && (th.contains(thai_core) || crate::segment::is_fully_known(thai_core, th))
    {
        return false;
    }
    // Colloquial/OOV Thai words with `?` (e.g. `หรอ?`, `ปะ?`) map `?` to `M`,
    // whereas uppercase acronyms (`ฑฤ?` -> `RAM`) have no lowercase letters.
    if word.ends_with('?')
        && word.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c))
        && english.chars().any(|c| c.is_ascii_lowercase())
    {
        return false;
    }
    english.chars().count() >= 2 && is_name(&english) && !crate::segment::is_fully_known(word, th)
}

/// Has `s` the shape of a name in code: a letter or `_` first, then letters,
/// digits and `_` (a member access `a.b` counts).
pub fn is_name(s: &str) -> bool {
    let mut parts = s.split('.');
    parts.all(|p| {
        let mut chars = p.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// English that is code by its shape alone: `camelCase`, `PascalCase` with a
/// second capital, `snake_case`, `CONSTANT` (two or more capitals and no
/// lower case), or anything with a digit or `_ . :: ->` in it.
/// Characters that exist on the QWERTY keyboard as Thai Kedmanee keys
/// but can never be part of a standard identifier in C/JS/Rust/Python/etc.
pub fn has_non_identifier_keys(word: &str) -> bool {
    word.contains(['\'', ';', '[', ']', '^', '/', '\\', '`'])
}

pub fn looks_like_identifier(word: &str) -> bool {
    if !word.is_ascii() || word.is_empty() || has_non_identifier_keys(word) {
        return false;
    }
    if word.contains(['_', '.', ':', '>', '(', ')', '[', ']', '{', '}', '=', '<'])
        || word.chars().any(|c| c.is_ascii_digit())
    {
        return true;
    }
    let letters: Vec<char> = word.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    let upper = letters.iter().filter(|c| c.is_ascii_uppercase()).count();
    let lower = letters.len() - upper;
    // CONSTANT
    if upper >= 2 && lower == 0 {
        return true;
    }
    // camelCase / PascalCase: a capital after a lower-case letter.
    letters
        .windows(2)
        .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase())
}

/// Is the caret in a comment or a string literal, judging by `before`, the
/// text before it (only its last line matters)?
pub fn line_is_prose(before: &str) -> bool {
    let line = before.rsplit(['\n', '\r']).next().unwrap_or("");
    let trimmed = line.trim_start();
    // Inside a block comment, continued: ` * text`.
    if trimmed.starts_with("* ") || trimmed == "*" {
        return true;
    }
    // Markdown headers, blockquotes, bullet lists, and task items
    if trimmed.starts_with("# ")
        || trimmed.starts_with("## ")
        || trimmed.starts_with("### ")
        || trimmed.starts_with("#### ")
        || trimmed.starts_with("##### ")
        || trimmed.starts_with("###### ")
        || trimmed.starts_with("> ")
        || trimmed.starts_with("- ")
        || trimmed.starts_with("+ ")
        || trimmed.starts_with("- [ ] ")
        || trimmed.starts_with("- [x] ")
        || trimmed.starts_with("- [X] ")
    {
        return true;
    }
    let chars: Vec<char> = line.chars().collect();
    let mut quote: Option<char> = None;
    let mut block = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if block {
            if c == '*' && next == Some('/') {
                block = false;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote {
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match (c, next) {
            ('/', Some('/')) => return true,
            ('/', Some('*')) => {
                block = true;
                i += 2;
                continue;
            }
            ('-', Some('-')) => return true,
            ('<', Some('!')) if chars[i..].starts_with(&['<', '!', '-', '-']) => return true,
            ('#', _) => return true,
            ('"' | '`', _) => quote = Some(c),
            // An apostrophe is a quote only where a string could start:
            // after an operator or space, not inside a word (`don't`).
            ('\'', _) if i == 0 || !chars[i - 1].is_ascii_alphanumeric() => quote = Some(c),
            _ => {}
        }
        i += 1;
    }
    block || quote.is_some()
}

/// Programs that write code, where Code mode is the default (the typist can
/// choose another mode for any of them).
/// AI workspaces such as Cursor inherit the global mode because their prompt
/// and editor can share the same executable.
pub const CODE_EDITORS: &[&str] = &[
    "code.exe",
    "code - insiders.exe",
    "positron.exe",
    "zed.exe",
    "fleet.exe",
    "lapce.exe",
    "devenv.exe",
    "idea64.exe",
    "pycharm64.exe",
    "webstorm64.exe",
    "clion64.exe",
    "goland64.exe",
    "rider64.exe",
    "phpstorm64.exe",
    "rubymine64.exe",
    "datagrip64.exe",
    "rustrover64.exe",
    "studio64.exe",
    "sublime_text.exe",
    "notepad++.exe",
    "eclipse.exe",
    "gvim.exe",
    "nvim-qt.exe",
    "nvim.exe",
    "vim.exe",
    "hx.exe",
    "emacs.exe",
];

/// Is `exe` (lower case) a code editor?
pub fn is_code_editor(exe: &str) -> bool {
    CODE_EDITORS.contains(&exe)
}

/// Returns true if `token` is CLI syntax: flag, path, env var, shell operator, or common CLI tool.
pub fn is_cli_syntax_token(token: &str) -> bool {
    let t = token.trim();
    if t.is_empty() {
        return false;
    }

    // 1. Shell operators & redirections
    if matches!(t, "|" | "||" | "&&" | ">" | ">>" | "<" | "<<" | "2>&1" | ";" | "&") {
        return true;
    }

    // 2. Flags: -v, -rf, --version, --help, -p, etc.
    if t.starts_with('-') && t.len() >= 2 {
        let rest = t.trim_start_matches('-');
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return true;
        }
    }

    // 3. Environment variables: $VAR, ${VAR}, %VAR%
    if (t.starts_with('$') && t.len() >= 2)
        || (t.starts_with('%') && t.ends_with('%') && t.len() >= 3)
    {
        return true;
    }

    // 4. File paths and relative directories:
    // Starts with /, \, ./, ../, ~, C:\
    if t.starts_with("./")
        || t.starts_with(".\\")
        || t.starts_with("../")
        || t.starts_with("..\\")
        || t.starts_with('~')
        || t.starts_with('/')
        || t.starts_with('\\')
    {
        return true;
    }
    // Drive letter: e.g. "C:\" or "D:/"
    if t.len() >= 3 && t.as_bytes()[1] == b':' && (t.as_bytes()[2] == b'/' || t.as_bytes()[2] == b'\\') {
        return true;
    }
    // File paths with extensions or slashes
    if t.contains('/') || t.contains('\\') {
        return true;
    }

    // Common file extensions in CLI and software projects
    const CLI_EXTS: &[&str] = &[
        ".sh", ".ps1", ".bat", ".cmd", ".json", ".yaml", ".yml",
        ".toml", ".lock", ".exe", ".dll", ".so", ".tar.gz", ".zip",
        ".py", ".rs", ".js", ".ts", ".go", ".c", ".cpp", ".h"
    ];
    for &ext in CLI_EXTS {
        if t.ends_with(ext) && t.len() > ext.len() {
            return true;
        }
    }

    // 5. Well-known CLI commands and binaries (lowercased ASCII)
    const CORE_CLI_COMMANDS: &[&str] = &[
        // Version control
        "git", "gh", "svn", "hg",
        // Containers & Infra
        "docker", "podman", "kubectl", "helm", "terraform", "aws", "gcloud", "az",
        // Languages, build tools, package managers
        "cargo", "rustc", "rustup", "npm", "pnpm", "yarn", "npx", "pip", "python", "python3", "py",
        "node", "deno", "bun", "go", "make", "cmake", "gradle", "mvn", "dotnet", "gem", "composer",
        // Common shell utilities
        "cd", "ls", "dir", "pwd", "mkdir", "rm", "rmdir", "cp", "mv", "cat", "type",
        "grep", "find", "curl", "wget", "ssh", "scp", "tar", "zip", "unzip",
        "chmod", "chown", "sudo", "kill", "ps", "top", "echo", "clear", "cls",
        "exit", "history", "man", "apt", "brew", "choco", "winget", "pwsh", "powershell", "cmd",
        "bash", "zsh", "sh"
    ];

    for &cmd in CORE_CLI_COMMANDS {
        if t.eq_ignore_ascii_case(cmd) {
            return true;
        }
    }

    false
}

/// Returns true if `token` is Markdown syntax: header, task list / bullet item,
/// blockquote, link syntax / URL, horizontal rule, or YAML frontmatter.
#[inline]
pub fn is_markdown_syntax_token(token: &str) -> bool {
    let t = token.trim();
    if t.is_empty() {
        return false;
    }

    // 1. Headers: #, ##, ###, ####, #####, ######
    if t.starts_with('#') && t.chars().all(|c| c == '#') && t.len() <= 6 {
        return true;
    }

    // 2. Task lists and checkboxes:
    // "- [ ]", "- [x]", "- [X]", "-[ ]", "-[x]", "-[X]", "[ ]", "[x]", "[X]"
    if matches!(
        t,
        "- [ ]" | "- [x]" | "- [X]" | "-[ ]" | "-[x]" | "-[X]" | "[ ]" | "[x]" | "[X]"
    ) {
        return true;
    }

    // 3. Bullet list markers:
    // "-", "*", "+"
    if matches!(t, "-" | "*" | "+") {
        return true;
    }

    // 4. Blockquotes:
    // ">", ">>", ">>>"
    if t.starts_with('>') && t.chars().all(|c| c == '>') {
        return true;
    }

    // 5. Horizontal rules & YAML frontmatter:
    // "---", "***", "___"
    if matches!(t, "---" | "***" | "___") {
        return true;
    }

    // 6. Markdown link delimiters and syntax wrappers:
    // "[", "]", "(", ")", "[]", "()", "![]"
    if matches!(t, "[" | "]" | "(" | ")" | "[]" | "()" | "![]") {
        return true;
    }

    // 7. URLs in markdown links: e.g. "https://...", "http://...", "ftp://..."
    if t.starts_with("https://") || t.starts_with("http://") || t.starts_with("ftp://") {
        return true;
    }

    // 8. Markdown link pattern: e.g. "[text](url)"
    if t.starts_with('[') && t.contains("](") && t.ends_with(')') {
        return true;
    }

    false
}

/// Real-time zero-allocation lexical state tracker for code editors, terminals,
/// and Markdown / knowledge base editors (Notion, Obsidian, Slack, GitHub).
/// Tracks comment, string, header, task list, quote, and link states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LexicalState {
    Code,
    LineComment,
    BlockComment,
    String(char), // quote character: '"', '\'', or '`'
    MarkdownHeader,
    MarkdownTask,
    MarkdownBlockquote,
    MarkdownLinkText,
    MarkdownLinkUrl,
    Frontmatter,
}

#[derive(Debug, Clone)]
pub struct LexicalTracker {
    state: LexicalState,
    prev_char: Option<char>,
    escaped: bool,
    /// Stack-allocated prefix buffer for line-start Markdown syntax (0 heap allocations).
    line_buf: [char; 8],
    line_buf_len: u8,
    is_line_start: bool,
    in_frontmatter: bool,
    parent_state: Option<LexicalState>,
}

impl Default for LexicalTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl LexicalTracker {
    pub const fn new() -> Self {
        Self {
            state: LexicalState::Code,
            prev_char: None,
            escaped: false,
            line_buf: ['\0'; 8],
            line_buf_len: 0,
            is_line_start: true,
            in_frontmatter: false,
            parent_state: None,
        }
    }

    pub fn reset(&mut self) {
        self.state = LexicalState::Code;
        self.prev_char = None;
        self.escaped = false;
        self.line_buf = ['\0'; 8];
        self.line_buf_len = 0;
        self.is_line_start = true;
        self.in_frontmatter = false;
        self.parent_state = None;
    }

    #[inline]
    pub fn state(&self) -> LexicalState {
        self.state
    }

    #[inline]
    pub fn is_prose(&self) -> bool {
        matches!(
            self.state,
            LexicalState::LineComment
                | LexicalState::BlockComment
                | LexicalState::String(_)
                | LexicalState::MarkdownHeader
                | LexicalState::MarkdownTask
                | LexicalState::MarkdownBlockquote
                | LexicalState::MarkdownLinkText
        )
    }

    /// Feeds a character into the lexical state machine (<= 35 ns).
    pub fn observe_char(&mut self, c: char) {
        let prev = self.prev_char;
        self.prev_char = Some(c);

        // 1. Newline resets line-based lexical state and restores line-start
        if c == '\n' || c == '\r' {
            self.prev_char = None;
            self.line_buf_len = 0;
            self.is_line_start = true;
            match self.state {
                LexicalState::LineComment
                | LexicalState::MarkdownHeader
                | LexicalState::MarkdownTask
                | LexicalState::MarkdownBlockquote
                | LexicalState::MarkdownLinkText
                | LexicalState::MarkdownLinkUrl
                | LexicalState::Code => {
                    self.state = if self.in_frontmatter {
                        LexicalState::Frontmatter
                    } else {
                        LexicalState::Code
                    };
                }
                LexicalState::String(q) if q != '`' => {
                    self.state = if self.in_frontmatter {
                        LexicalState::Frontmatter
                    } else {
                        LexicalState::Code
                    };
                }
                LexicalState::Frontmatter => {
                    // Stays in frontmatter across lines
                }
                _ => {}
            }
            return;
        }

        // 2. Active Frontmatter processing
        if self.state == LexicalState::Frontmatter {
            if self.is_line_start {
                if c == '-' && (self.line_buf_len as usize) < self.line_buf.len() {
                    self.line_buf[self.line_buf_len as usize] = '-';
                    self.line_buf_len += 1;
                    if self.line_buf_len == 3
                        && self.line_buf[0] == '-'
                        && self.line_buf[1] == '-'
                        && self.line_buf[2] == '-'
                    {
                        self.in_frontmatter = false;
                        self.state = LexicalState::Code;
                        self.is_line_start = false;
                    }
                    return;
                }
                self.is_line_start = false;
            }
            return;
        }

        // 3. Active Markdown link processing
        if self.state == LexicalState::MarkdownLinkText {
            if c == ']' {
                self.state = LexicalState::Code;
            }
            return;
        }
        if self.state == LexicalState::MarkdownLinkUrl {
            if c == ')' {
                self.state = self.parent_state.take().unwrap_or(LexicalState::Code);
            }
            return;
        }
        if prev == Some(']') && c == '(' {
            self.state = LexicalState::MarkdownLinkUrl;
            return;
        }

        // 4. LineComment processing (including Markdown headers before space, and frontmatter detection)
        if self.state == LexicalState::LineComment {
            if c == '#' && self.is_line_start && (self.line_buf_len as usize) < 6 {
                self.line_buf[self.line_buf_len as usize] = '#';
                self.line_buf_len += 1;
                return;
            }
            if c == ' '
                && self.is_line_start
                && self.line_buf_len > 0
                && self.line_buf[..self.line_buf_len as usize].iter().all(|&ch| ch == '#')
            {
                self.state = LexicalState::MarkdownHeader;
                self.is_line_start = false;
                return;
            }
            if c == '-'
                && self.is_line_start
                && self.line_buf_len == 2
                && self.line_buf[0] == '-'
                && self.line_buf[1] == '-'
            {
                self.line_buf[2] = '-';
                self.line_buf_len = 3;
                self.state = LexicalState::Frontmatter;
                self.in_frontmatter = true;
                self.is_line_start = false;
                return;
            }
            self.is_line_start = false;
            return;
        }

        // 5. BlockComment processing
        if self.state == LexicalState::BlockComment {
            if prev == Some('*') && c == '/' {
                self.state = LexicalState::Code;
            }
            return;
        }

        // 6. String literal processing
        if let LexicalState::String(q) = self.state {
            if self.escaped {
                self.escaped = false;
                return;
            }
            if c == '\\' {
                self.escaped = true;
                return;
            }
            if c == q {
                self.state = LexicalState::Code;
            }
            return;
        }

        // 7. MarkdownTask processing (task lists and bullet lists)
        if self.state == LexicalState::MarkdownTask {
            if self.is_line_start {
                if self.line_buf_len == 2 && c == '[' {
                    self.line_buf[2] = '[';
                    self.line_buf_len = 3;
                    return;
                }
                if self.line_buf_len == 3 && (c == ' ' || c == 'x' || c == 'X') {
                    self.line_buf[3] = c;
                    self.line_buf_len = 4;
                    return;
                }
                if self.line_buf_len == 4 && c == ']' {
                    self.line_buf[4] = ']';
                    self.line_buf_len = 5;
                    return;
                }
                if self.line_buf_len == 5 && c == ' ' {
                    self.line_buf[5] = ' ';
                    self.line_buf_len = 6;
                    self.is_line_start = false;
                    return;
                }
                self.is_line_start = false;
            }
            if c == '[' && prev.map_or(true, |p| !p.is_ascii_alphanumeric()) {
                self.parent_state = Some(self.state);
                self.state = LexicalState::MarkdownLinkText;
                self.is_line_start = false;
                return;
            }
            return;
        }

        // 8. MarkdownBlockquote and MarkdownHeader processing
        if self.state == LexicalState::MarkdownBlockquote || self.state == LexicalState::MarkdownHeader {
            if c == '[' && prev.map_or(true, |p| !p.is_ascii_alphanumeric()) {
                self.parent_state = Some(self.state);
                self.state = LexicalState::MarkdownLinkText;
                self.is_line_start = false;
                return;
            }
            return;
        }

        // 9. LexicalState::Code processing
        // Link text starting in code mode (must not be preceded by alphanumeric e.g. arr[i])
        if c == '[' && prev.map_or(true, |p| !p.is_ascii_alphanumeric()) {
            self.parent_state = Some(self.state);
            self.state = LexicalState::MarkdownLinkText;
            self.is_line_start = false;
            return;
        }

        // Line-start syntax triggers
        if self.is_line_start {
            // Indentation
            if (c == ' ' || c == '\t') && self.line_buf_len == 0 {
                return;
            }

            // '#' starts LineComment (which may become MarkdownHeader on ' ')
            if c == '#' {
                self.line_buf[0] = '#';
                self.line_buf_len = 1;
                self.state = LexicalState::LineComment;
                return;
            }

            // '>' starts blockquote buffer
            if c == '>' {
                if (self.line_buf_len as usize) < self.line_buf.len() {
                    self.line_buf[self.line_buf_len as usize] = '>';
                    self.line_buf_len += 1;
                }
                return;
            }
            if c == ' '
                && self.line_buf_len > 0
                && self.line_buf[..self.line_buf_len as usize].iter().all(|&ch| ch == '>')
            {
                self.state = LexicalState::MarkdownBlockquote;
                self.is_line_start = false;
                return;
            }

            // '-' at line start (could be bullet, task, SQL comment, or frontmatter)
            if c == '-' {
                if self.line_buf_len == 0 {
                    self.line_buf[0] = '-';
                    self.line_buf_len = 1;
                    return;
                }
                if self.line_buf_len == 1 && self.line_buf[0] == '-' {
                    self.line_buf[1] = '-';
                    self.line_buf_len = 2;
                    self.state = LexicalState::LineComment;
                    return;
                }
            }
            if c == ' ' && self.line_buf_len == 1 && self.line_buf[0] == '-' {
                self.line_buf[1] = ' ';
                self.line_buf_len = 2;
                self.state = LexicalState::MarkdownTask;
                return;
            }

            // '*' or '+' bullet item
            if (c == '*' || c == '+') && self.line_buf_len == 0 {
                self.line_buf[0] = c;
                self.line_buf_len = 1;
                return;
            }
            if c == ' ' && self.line_buf_len == 1 && (self.line_buf[0] == '*' || self.line_buf[0] == '+') {
                self.state = LexicalState::MarkdownTask;
                self.is_line_start = false;
                return;
            }

            self.is_line_start = false;
        }

        // C/Rust line comments: '//'
        if prev == Some('/') && c == '/' {
            self.state = LexicalState::LineComment;
            return;
        }
        // C/Rust block comments: '/*'
        if prev == Some('/') && c == '*' {
            self.state = LexicalState::BlockComment;
            return;
        }
        // SQL/Lua line comments: '--' (mid-line)
        if prev == Some('-') && c == '-' {
            self.state = LexicalState::LineComment;
            return;
        }
        // Python/Bash/YAML line comments: '#' (mid-line)
        if c == '#' {
            self.state = LexicalState::LineComment;
            return;
        }
        // String delimiters: '"' or '`'
        if c == '"' || c == '`' {
            self.state = LexicalState::String(c);
            self.escaped = false;
            return;
        }
        // Single quote: string only if preceded by whitespace, operator, or start of line
        if c == '\'' && prev.map_or(true, |p| !p.is_ascii_alphanumeric()) {
            self.state = LexicalState::String('\'');
            self.escaped = false;
        }
    }

    /// Handles backspace by resetting prev_char to avoid spurious transitions.
    pub fn observe_backspace(&mut self) {
        self.prev_char = None;
        if self.is_line_start && self.line_buf_len > 0 {
            self.line_buf_len -= 1;
            if self.line_buf_len == 0 && matches!(
                self.state,
                LexicalState::MarkdownHeader
                    | LexicalState::MarkdownTask
                    | LexicalState::MarkdownBlockquote
                    | LexicalState::LineComment
            ) {
                self.state = LexicalState::Code;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict;

    #[test]
    fn comments_and_strings_are_prose() {
        assert!(line_is_prose("    // อธิบาย "));
        assert!(line_is_prose("x = 1  # note "));
        assert!(line_is_prose("let s = \"hello "));
        assert!(line_is_prose("const s = `tem"));
        assert!(line_is_prose("/* start "));
        assert!(line_is_prose(" * continued "));
        assert!(line_is_prose("SELECT 1 -- why "));
        assert!(line_is_prose("<!-- note "));
        assert!(line_is_prose("print('hi "));
        assert!(line_is_prose("fn a() {}\n// next line "));
    }

    #[test]
    fn code_is_not_prose() {
        assert!(!line_is_prose("let x = "));
        assert!(!line_is_prose("let s = \"done\"; let t = "));
        assert!(!line_is_prose("/* done */ let y = "));
        assert!(!line_is_prose("let s = \"a \\\" b\"; "));
        assert!(!line_is_prose("// old line\nlet z = "));
        assert!(!line_is_prose("fn it(&self) -> "));
        // An apostrophe inside a word is not a quote.
        assert!(!line_is_prose("dont't = "));
    }

    #[test]
    fn names_have_a_shape() {
        for w in [
            "getUserName",
            "snake_case",
            "MAX_SIZE",
            "HTTP",
            "x1",
            "a.b",
            "std::io",
            "a->b",
        ] {
            assert!(looks_like_identifier(w), "{w}");
        }
        for w in ["hello", "Hello", "correct", "I", "", "สวัสดี"] {
            assert!(!looks_like_identifier(w), "{w}");
        }
        assert!(is_name("asdf"));
        assert!(is_name("self.value"));
        assert!(is_name("_x9"));
        assert!(!is_name("9x"));
        assert!(!is_name("a-b"));
    }

    #[test]
    fn thai_keys_in_code_become_the_name_typed() {
        let th = dict::thai();
        // `asdf` typed on the Thai keyboard: not a word, but a name.
        let typed = crate::layout::en_to_th("asdf");
        assert_eq!(
            verdict(&typed, InputLayout::ThaiKedmanee, None, Some(false), th),
            Verdict::Fix("asdf".into())
        );
        assert_eq!(
            verdict(&typed, InputLayout::ThaiKedmanee, None, None, th),
            Verdict::Hint("asdf".into())
        );
        // In a comment Thai is at home: only a sure fix.
        assert_eq!(
            verdict(&typed, InputLayout::ThaiKedmanee, None, Some(true), th),
            Verdict::Leave
        );
        // Real Thai words are left alone even in code.
        assert_eq!(
            verdict("สวัสดี", InputLayout::ThaiKedmanee, None, Some(false), th),
            Verdict::Leave
        );
    }

    #[test]
    fn english_keys_become_thai_only_in_prose() {
        let th = dict::thai();
        let d = Some("สวัสดี");
        assert_eq!(
            verdict("l;ylfu", InputLayout::UsQwerty, d, Some(true), th),
            Verdict::Fix("สวัสดี".into())
        );
        assert_eq!(
            verdict("l;ylfu", InputLayout::UsQwerty, d, Some(false), th),
            Verdict::Leave
        );
        assert_eq!(
            verdict("l;ylfu", InputLayout::UsQwerty, d, None, th),
            Verdict::Hint("สวัสดี".into())
        );
        // A name is never Thai, wherever it is.
        assert_eq!(
            verdict("getUser", InputLayout::UsQwerty, Some("เ"), Some(true), th),
            Verdict::Leave
        );
        // Words typed on QWERTY with punctuation/digits for Thai keys (me'ko5^d -> ทำงานถูก)
        assert!(!looks_like_identifier("me'ko5^d"));
        assert!(!looks_like_identifier("l;ylfu"));
        assert_eq!(
            verdict(
                "me'ko5^d",
                InputLayout::UsQwerty,
                Some("ทำงานถูก"),
                Some(true),
                th
            ),
            Verdict::Fix("ทำงานถูก".into())
        );
    }

    #[test]
    fn editors_are_known() {
        assert!(is_code_editor("code.exe"));
        assert!(!is_code_editor("notepad.exe"));
        assert!(CODE_EDITORS.iter().all(|e| *e == e.to_lowercase()));
    }

    #[test]
    fn agent_workspaces_do_not_default_to_code_mode() {
        for exe in ["cursor.exe", "windsurf.exe", "antigravity.exe", "trae.exe"] {
            assert!(!is_code_editor(exe), "{exe} defaulted to Code mode");
        }
    }

    #[test]
    fn thai_words_with_question_mark_stay_thai_in_code_mode() {
        let th = dict::thai();
        for w in [
            "อะไร?", "ได้?", "นะ?", "เหรอ?", "หรอ?", "ปะ?", "ได้ไหม?", "ใช่ไหม?", "มืด?",
        ] {
            assert_eq!(
                verdict(w, InputLayout::ThaiKedmanee, None, Some(false), th),
                Verdict::Leave,
                "{w} should stay Thai in Code mode"
            );
        }
        assert_eq!(
            verdict("ฑฤ?", InputLayout::ThaiKedmanee, None, Some(false), th),
            Verdict::Fix("RAM".into())
        );
    }
}
