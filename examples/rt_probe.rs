//! Tooling around the Mac test report (docs/MAC_TEST_PLAN.md).
//!
//!     cargo run --example rt_probe -- selfcheck
//!     cargo run --example rt_probe -- validate report.json
//!     cargo run --example rt_probe -- summarize a.json b.json > summary.md
//!
//! `selfcheck` proves the shared core gives the same answers on the tester's
//! machine. `validate` rejects any report that has a field outside the
//! contract (privacy: the only free text is `observed` and `notes`, 200
//! characters each). `summarize` merges reports into one markdown table.
//! No dependencies: the JSON reader below is just enough for the contract.

use righttype::dict;
use righttype::policy::InputLayout;
use righttype::sim::Engine;

// ---------- selfcheck ----------

/// (layout, keys as typed on US QWERTY, boundary, expected screen)
const CASES: &[(InputLayout, &str, char, &str)] = &[
    (InputLayout::UsQwerty, "l;ylfu", ' ', "สวัสดี "),
    (InputLayout::ThaiKedmanee, "hello", ' ', "hello "),
    (InputLayout::UsQwerty, "hello", ' ', "hello "),
    (InputLayout::ThaiKedmanee, "l;ylfu", ' ', "สวัสดี "),
];

fn selfcheck() -> bool {
    let (en, th) = (dict::english(), dict::thai());
    let mut ok = true;
    for (layout, keys, boundary, want) in CASES {
        let mut e = Engine::new(en, th, *layout);
        for k in keys.chars() {
            e.key(k);
        }
        e.boundary(*boundary);
        let _ = e.take_edit();
        let pass = e.screen == *want;
        ok &= pass;
        println!(
            "{} {:?} {keys} -> {:?}{}",
            if pass { "PASS" } else { "FAIL" },
            layout,
            e.screen,
            if pass { String::new() } else { format!(" (want {want:?})") }
        );
    }
    println!(
        "machine: os={} arch={}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{}", if ok { "SELFCHECK PASS" } else { "SELFCHECK FAIL" });
    ok
}

// ---------- minimal JSON ----------

#[derive(Debug, Clone, PartialEq)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> P<'a> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> Result<(), String> {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", c as char, self.i))
        }
    }
    fn lit(&mut self, w: &str, v: J) -> Result<J, String> {
        if self.s[self.i..].starts_with(w.as_bytes()) {
            self.i += w.len();
            Ok(v)
        } else {
            Err(format!("bad token at byte {}", self.i))
        }
    }
    fn value(&mut self) -> Result<J, String> {
        self.ws();
        match self.s.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut m = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(J::Obj(m));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.eat(b':')?;
                    m.push((k, self.value()?));
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(J::Obj(m));
                        }
                        _ => return Err(format!("bad object at byte {}", self.i)),
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(J::Arr(v));
                }
                loop {
                    v.push(self.value()?);
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(J::Arr(v));
                        }
                        _ => return Err(format!("bad array at byte {}", self.i)),
                    }
                }
            }
            Some(b'"') => Ok(J::Str(self.string()?)),
            Some(b't') => self.lit("true", J::Bool(true)),
            Some(b'f') => self.lit("false", J::Bool(false)),
            Some(b'n') => self.lit("null", J::Null),
            Some(c) if c.is_ascii_digit() || *c == b'-' => {
                let st = self.i;
                while self.i < self.s.len()
                    && matches!(self.s[self.i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[st..self.i])
                    .ok()
                    .and_then(|t| t.parse().ok())
                    .map(J::Num)
                    .ok_or_else(|| format!("bad number at byte {st}"))
            }
            _ => Err(format!("unexpected input at byte {}", self.i)),
        }
    }
    fn string(&mut self) -> Result<String, String> {
        if self.s.get(self.i) != Some(&b'"') {
            return Err(format!("expected string at byte {}", self.i));
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let c = *self.s.get(self.i).ok_or("unterminated string")?;
            self.i += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let e = *self.s.get(self.i).ok_or("bad escape")?;
                    self.i += 1;
                    let ch = match e {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'"' | b'\\' | b'/' => e as char,
                        b'u' => {
                            let h = self.s.get(self.i..self.i + 4).ok_or("bad \\u escape")?;
                            self.i += 4;
                            let n = u32::from_str_radix(std::str::from_utf8(h).unwrap_or("x"), 16)
                                .map_err(|_| "bad \\u escape")?;
                            char::from_u32(n).unwrap_or('\u{fffd}')
                        }
                        _ => return Err("bad escape".into()),
                    };
                    let mut b = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut b).as_bytes());
                }
                _ => out.push(c),
            }
        }
        String::from_utf8(out).map_err(|_| "invalid UTF-8 in string".into())
    }
}

fn parse(text: &str) -> Result<J, String> {
    let mut p = P { s: text.as_bytes(), i: 0 };
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("trailing data at byte {}", p.i));
    }
    Ok(v)
}

// ---------- report contract ----------

const IDS: &[&str] = &[
    "P1", "P2", "P3", "P4", "P5", "P6", "T1", "T2", "T3", "T4", "S1", "S2", "S3", "S4", "K1",
    "K2", "W1", "W2", "W3", "W4", "W5", "W6", "W7", "I1", "I2", "I3", "I4", "I5", "M1",
];
const STATUSES: &[&str] = &["pass", "fail", "skip", "unknown"];
const MAX_TEXT: usize = 200;
const MAX_SHORT: usize = 40;

struct Report {
    tester: String,
    machine: String,
    /// (id, status)
    results: Vec<(String, String)>,
}

fn obj<'a>(v: &'a J, what: &str) -> Result<&'a [(String, J)], String> {
    match v {
        J::Obj(m) => Ok(m),
        _ => Err(format!("{what} must be an object")),
    }
}

/// Only `allowed` keys may appear; each at most once.
fn check_keys(m: &[(String, J)], allowed: &[&str], what: &str) -> Result<(), String> {
    for (i, (k, _)) in m.iter().enumerate() {
        if !allowed.contains(&k.as_str()) {
            return Err(format!("{what}: unknown field \"{k}\""));
        }
        if m[..i].iter().any(|(o, _)| o == k) {
            return Err(format!("{what}: duplicate field \"{k}\""));
        }
    }
    Ok(())
}

fn get<'a>(m: &'a [(String, J)], k: &str) -> Option<&'a J> {
    m.iter().find(|(n, _)| n == k).map(|(_, v)| v)
}

fn text(
    m: &[(String, J)],
    k: &str,
    max: usize,
    required: bool,
    what: &str,
) -> Result<Option<String>, String> {
    match get(m, k) {
        None if required => Err(format!("{what}: missing \"{k}\"")),
        None => Ok(None),
        Some(J::Str(s)) => {
            let n = s.chars().count();
            if n > max {
                Err(format!("{what}.{k}: {n} characters, limit {max}"))
            } else if required && s.is_empty() {
                Err(format!("{what}.{k}: empty"))
            } else if s.chars().any(|c| c.is_control()) {
                Err(format!("{what}.{k}: control characters"))
            } else {
                Ok(Some(s.clone()))
            }
        }
        Some(_) => Err(format!("{what}.{k} must be a string")),
    }
}

fn validate_report(src: &str) -> Result<Report, String> {
    let root = parse(src)?;
    let top = obj(&root, "report")?;
    check_keys(top, &["schema", "tester", "created", "tool", "machine", "results"], "report")?;
    if get(top, "schema") != Some(&J::Num(1.0)) {
        return Err("report: schema must be 1".into());
    }
    let tester = text(top, "tester", MAX_SHORT, true, "report")?.unwrap();
    text(top, "created", MAX_SHORT, true, "report")?;
    if let Some(t) = get(top, "tool") {
        let t = obj(t, "tool")?;
        check_keys(t, &["name", "version"], "tool")?;
        text(t, "name", MAX_SHORT, true, "tool")?;
        text(t, "version", MAX_SHORT, true, "tool")?;
    }
    let m = obj(get(top, "machine").ok_or("report: missing \"machine\"")?, "machine")?;
    check_keys(m, &["os", "version", "build", "arch"], "machine")?;
    let os = text(m, "os", MAX_SHORT, true, "machine")?.unwrap();
    let ver = text(m, "version", MAX_SHORT, false, "machine")?;
    text(m, "build", MAX_SHORT, false, "machine")?;
    let arch = text(m, "arch", MAX_SHORT, true, "machine")?.unwrap();
    let machine = format!("{os} {} {arch}", ver.unwrap_or_default()).replace("  ", " ");

    let J::Arr(items) = get(top, "results").ok_or("report: missing \"results\"")? else {
        return Err("results must be an array".into());
    };
    let mut results: Vec<(String, String)> = Vec::new();
    for (n, it) in items.iter().enumerate() {
        let what = format!("results[{n}]");
        let r = obj(it, &what)?;
        check_keys(r, &["id", "status", "observed", "metrics", "app", "notes"], &what)?;
        let id = text(r, "id", MAX_SHORT, true, &what)?.unwrap();
        if !IDS.contains(&id.as_str()) {
            return Err(format!("{what}: unknown test id \"{id}\""));
        }
        if results.iter().any(|(o, _)| *o == id) {
            return Err(format!("{what}: duplicate test id \"{id}\""));
        }
        let status = text(r, "status", MAX_SHORT, true, &what)?.unwrap();
        if !STATUSES.contains(&status.as_str()) {
            return Err(format!("{what}: bad status \"{status}\""));
        }
        text(r, "observed", MAX_TEXT, false, &what)?;
        text(r, "notes", MAX_TEXT, false, &what)?;
        if let Some(app) = text(r, "app", 100, false, &what)? {
            if !app.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
                return Err(format!("{what}.app: must be a bundle id (letters, digits, . _ -)"));
            }
        }
        if let Some(mt) = get(r, "metrics") {
            for (k, v) in obj(mt, &format!("{what}.metrics"))? {
                if !matches!(v, J::Num(_)) || k.chars().count() > MAX_SHORT {
                    return Err(format!("{what}.metrics.{k}: numbers only, short names"));
                }
            }
        }
        results.push((id, status));
    }
    Ok(Report { tester, machine, results })
}

fn summarize(reports: &[Report]) -> String {
    let mut out = String::from("| id |");
    let mut rule = String::from("|---|");
    for r in reports {
        out += &format!(" {} ({}) |", r.machine, r.tester);
        rule += "---|";
    }
    out += &format!("\n{rule}\n");
    let mut uncovered = Vec::new();
    for id in IDS {
        out += &format!("| {id} |");
        let mut any = false;
        for r in reports {
            let s = r.results.iter().find(|(i, _)| i == id).map(|(_, s)| s.as_str());
            any |= s.is_some();
            out += &format!(" {} |", s.unwrap_or("-"));
        }
        if !any {
            uncovered.push(*id);
        }
        out.push('\n');
    }
    out += &format!(
        "\nNot covered by any report: {}\n",
        if uncovered.is_empty() { "none".to_string() } else { uncovered.join(", ") }
    );
    out
}

fn load(path: &str) -> Result<Report, String> {
    let src = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    validate_report(&src).map_err(|e| format!("{path}: {e}"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("selfcheck") => !selfcheck() as i32,
        Some("validate") if args.len() == 2 => match load(&args[1]) {
            Ok(r) => {
                println!("OK: {} results from {}", r.results.len(), r.machine);
                0
            }
            Err(e) => {
                eprintln!("INVALID: {e}");
                1
            }
        },
        Some("summarize") if args.len() >= 2 => {
            let rs: Result<Vec<_>, _> = args[1..].iter().map(|p| load(p)).collect();
            match rs {
                Ok(rs) => {
                    print!("{}", summarize(&rs));
                    0
                }
                Err(e) => {
                    eprintln!("INVALID: {e}");
                    1
                }
            }
        }
        _ => {
            eprintln!("usage: rt_probe selfcheck | validate <report.json> | summarize <report.json>...");
            2
        }
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../docs/samples/report.example.json");

    fn with(from: &str, to: &str) -> String {
        assert!(SAMPLE.contains(from), "sample lacks {from}");
        SAMPLE.replacen(from, to, 1)
    }

    #[test]
    fn sample_is_valid() {
        let r = validate_report(SAMPLE).unwrap();
        assert_eq!(r.results.len(), 3);
        assert_eq!(r.machine, "macOS 15.1 arm64");
    }

    #[test]
    fn invalid_reports_are_rejected() {
        let long = "x".repeat(201);
        let cases = [
            (with("\"tester\"", "\"typed\": \"hi\", \"tester\""), "unknown field"),
            (with("\"id\": \"P2\"", "\"id\": \"P2\", \"url\": \"x\""), "unknown field"),
            (with("short note typed by the tester", &long), "limit"),
            (with("\"id\": \"P2\"", "\"id\": \"Z9\""), "unknown test id"),
            (with("\"pass\"", "\"maybe\""), "bad status"),
            (with("\"schema\": 1", "\"schema\": 2"), "schema"),
            (with("com.apple.TextEdit", "https://example.com/a b"), "bundle id"),
            (with("\"id\": \"S1\"", "\"id\": \"P2\""), "duplicate"),
        ];
        for (src, want) in cases {
            let e = validate_report(&src).err().expect("should be rejected");
            assert!(e.contains(want), "{e:?} should mention {want:?}");
        }
    }

    #[test]
    fn summary_lists_uncovered_ids() {
        let r = validate_report(SAMPLE).unwrap();
        let md = summarize(&[r]);
        assert!(md.contains("| P2 | pass |"));
        assert!(md.contains("| W5 | skip |"));
        assert!(md.contains("Not covered by any report: P1, P3"));
    }

    #[test]
    fn selfcheck_passes() {
        assert!(selfcheck());
    }
}
