//! Dependency-free release-mode latency gate for the production policies.

use std::hint::black_box;
use std::time::{Duration, Instant};

use righttype::dict;
use righttype::policy::{self, InputLayout};

const BATCHES: usize = 50;
const OPS_PER_BATCH: usize = 1_000;
const AVERAGE_BUDGET: Duration = Duration::from_nanos(6_500);
const BUDGET: Duration = Duration::from_millis(1);

fn main() {
    let en = dict::english();
    let th = dict::thai();
    // Warm lazy dictionary initialization before measurement.
    black_box(policy::detect_token(
        "แนพพำแะ",
        InputLayout::ThaiKedmanee,
        en,
        th,
    ));

    measure("boundary", |index| {
        let (token, layout) = if index % 2 == 0 {
            ("แนพพำแะ", InputLayout::ThaiKedmanee)
        } else {
            ("l;ylfu", InputLayout::UsQwerty)
        };
        black_box(policy::detect_token(token, layout, en, th));
    });

    righttype::english::warm();
    measure("live English", |index| {
        let samples = ["้ำสสน", "ันีะีิำ", "เพนีย", "สวัสดีครับ"];
        black_box(policy::live_english(samples[index % samples.len()], en, th));
    });

    let focus = format!("ใช้{}", righttype::layout::en_to_th("focus"));
    let group = format!("{}แล้ว", righttype::layout::en_to_th("group"));
    measure("contextual boundary", |index| {
        let (previous, current) = if index % 2 == 0 {
            (focus.as_str(), group.as_str())
        } else {
            ("ข้อความภาษาไทย", "ตัวอย่างทั่วไป")
        };
        black_box(policy::contextual_reading(
            [Some(previous), None],
            current,
            th,
        ));
    });

    let joined = [
        ("cdhbug", InputLayout::UsQwerty),
        ("เปิดญฑด่วน", InputLayout::ThaiKedmanee),
    ];
    measure("joined prose", |index| {
        let (token, layout) = joined[index % joined.len()];
        black_box(policy::detect_token(token, layout, en, th));
    });

    let slips = [
        ("hrllo", InputLayout::UsQwerty),
        ("กางเดง", InputLayout::ThaiKedmanee),
    ];
    measure("adjacent-key spelling", |index| {
        let (token, layout) = slips[index % slips.len()];
        black_box(policy::adjacent_key_spelling(token, layout, en, th));
    });
}

fn measure(policy: &str, mut check: impl FnMut(usize)) {
    let mut total = Duration::ZERO;
    let mut worst_average = Duration::ZERO;
    for batch in 0..BATCHES {
        let started = Instant::now();
        for index in 0..OPS_PER_BATCH {
            check(batch + index);
        }
        let elapsed = started.elapsed();
        total += elapsed;
        worst_average = worst_average.max(elapsed / OPS_PER_BATCH as u32);
    }

    let operations = (BATCHES * OPS_PER_BATCH) as u32;
    let average = total / operations;
    println!(
        "production {policy} policy: {operations} ops, average {average:?}, worst batch average {worst_average:?}"
    );
    assert!(
        total <= AVERAGE_BUDGET * operations,
        "{policy} policy exceeded the {AVERAGE_BUDGET:?} average release budget"
    );
    assert!(
        worst_average < BUDGET,
        "{policy} policy exceeded the {:?} per-token release budget",
        BUDGET
    );
}
