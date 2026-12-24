use righttype::ui_layout::{
    layout, rail_width, BandKind, FigureSlot, LayoutConfig, LayoutResult, Rect96, RowControl,
    RowSpec, StackItem, MAX_CONTENT_W, PAD_BOTTOM, RAIL_MAX_W, RAIL_MIN_W,
};

fn overlaps(a: Rect96, b: Rect96) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

fn find_rc(res: &LayoutResult, id: u16) -> Rect96 {
    res.placed
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("missing placed control {id}"))
        .rc
}

fn assert_invariants(res: &LayoutResult, cfg: &LayoutConfig) {
    let min_x = res.content_x;
    let max_x = res.content_x + res.content_w;
    for (i, a) in res.placed.iter().enumerate() {
        assert!(a.rc.2 > 0 && a.rc.3 > 0, "non-positive size for id {}", a.id);
        assert!(
            a.rc.0 >= min_x && a.rc.0 + a.rc.2 <= max_x,
            "control {} {:?} out of content bounds [{}..{}]",
            a.id,
            a.rc,
            min_x,
            max_x
        );
        for b in &res.placed[i + 1..] {
            assert!(
                !overlaps(a.rc, b.rc),
                "controls {} {:?} and {} {:?} overlap",
                a.id,
                a.rc,
                b.id,
                b.rc
            );
        }
    }
    let max_bottom = res
        .placed
        .iter()
        .map(|p| p.rc.1 + p.rc.3)
        .chain(res.bands.iter().map(|b| b.rc.1 + b.rc.3))
        .max()
        .unwrap_or(cfg.pad_top);
    assert!(
        res.height >= max_bottom + cfg.pad_bottom,
        "height {} smaller than max_bottom {} + pad_bottom {}",
        res.height,
        max_bottom,
        cfg.pad_bottom
    );
}

#[test]
fn longer_description_grows_row_and_pushes_later_rows() {
    let items = vec![
        StackItem::Row(RowSpec::new(1).sub(2).control(RowControl::Single(3))),
        StackItem::Row(RowSpec::new(4).sub(5).control(RowControl::Single(6))),
    ];
    let cfg = LayoutConfig::for_pane(240, 620, 100);

    let short = layout(&items, &cfg, &|id, _w| match id {
        2 | 5 => (200, 22),
        3 | 6 => (90, 30),
        _ => (180, 23),
    });
    let tall = layout(&items, &cfg, &|id, w| match id {
        2 => (w, 66), // 3 wrapped lines instead of 1
        5 => (200, 22),
        3 | 6 => (90, 30),
        _ => (180, 23),
    });

    assert_invariants(&short, &cfg);
    assert_invariants(&tall, &cfg);
    assert_eq!(find_rc(&short, 4).1 + 44, find_rc(&tall, 4).1);
    assert_eq!(short.height + 44, tall.height);
}

#[test]
fn whole_page_stacks_below_threshold_width_or_at_large_text_scale() {
    let items = vec![
        StackItem::Row(RowSpec::new(10).sub(11).control(RowControl::Single(12))),
        StackItem::Row(RowSpec::new(20).control(RowControl::Segment {
            ids: vec![21, 22, 23],
            min_h: 28,
            track_tag: 200,
        })),
    ];
    let measure = |id: u16, _w: i32| match id {
        12 => (100, 30),
        21..=23 => (60, 28),
        _ => (160, 23),
    };

    // 600 px pane @ 100%: content_w = 540, text_col = 540 - 24 - 240 = 276 >= 230 -> side-by-side.
    let wide_cfg = LayoutConfig::for_pane(0, 600, 100);
    let wide = layout(&items, &wide_cfg, &measure);
    assert!(!wide.stacked);
    assert!(find_rc(&wide, 12).0 > find_rc(&wide, 10).0 + find_rc(&wide, 10).2);
    assert!(find_rc(&wide, 21).0 > find_rc(&wide, 20).0);

    // 500 px pane @ 100%: content_w = 440, text_col = 440 - 24 - 240 = 176 < 230 -> whole page stacks.
    let narrow_cfg = LayoutConfig::for_pane(0, 500, 100);
    let narrow = layout(&items, &narrow_cfg, &measure);
    assert!(narrow.stacked);
    assert_eq!(find_rc(&narrow, 12).0, find_rc(&narrow, 10).0);
    assert!(find_rc(&narrow, 12).1 > find_rc(&narrow, 11).1);
    assert_eq!(find_rc(&narrow, 21).0, find_rc(&narrow, 20).0 + 2);
    assert!(find_rc(&narrow, 21).1 > find_rc(&narrow, 20).1);

    // 600 px pane @ 200% text scale: right_col = 480 -> text_col < 230 -> whole page stacks.
    let big_text_cfg = LayoutConfig::for_pane(0, 600, 200);
    let big_text = layout(&items, &big_text_cfg, &measure);
    assert!(big_text.stacked);
    assert_invariants(&wide, &wide_cfg);
    assert_invariants(&narrow, &narrow_cfg);
    assert_invariants(&big_text, &big_text_cfg);
}

#[test]
fn wide_viewport_clamps_content_width_to_max() {
    let items = vec![
        StackItem::Title(1),
        StackItem::Row(RowSpec::new(2).control(RowControl::Single(3))),
    ];
    let cfg = LayoutConfig::for_pane(240, 1400, 100);
    let res = layout(&items, &cfg, &|_, _| (120, 28));
    assert_eq!(res.content_w, MAX_CONTENT_W);
    assert_invariants(&res, &cfg);
}

#[test]
fn more_expander_hides_or_places_indented_paragraph_with_bar() {
    let make = |open: bool| {
        vec![
            StackItem::Row(
                RowSpec::new(1)
                    .sub(2)
                    .more(3, 4, open)
                    .control(RowControl::Single(5)),
            ),
            StackItem::Row(RowSpec::new(6).control(RowControl::Single(7))),
        ]
    };
    let cfg = LayoutConfig::for_pane(0, 620, 100);
    let measure = |id: u16, w: i32| match id {
        3 => (60, 24),
        4 => (w, 44),
        5 | 7 => (100, 30),
        _ => (180, 22),
    };

    let closed = layout(&make(false), &cfg, &measure);
    assert!(closed.hidden.contains(&4));
    assert!(closed.placed.iter().all(|p| p.id != 4));
    assert!(!closed.bands.iter().any(|b| b.kind == BandKind::MoreBar));

    let opened = layout(&make(true), &cfg, &measure);
    assert!(!opened.hidden.contains(&4));
    let mb = find_rc(&opened, 4);
    assert_eq!(mb.0, opened.content_x + 12);
    assert!(opened
        .bands
        .iter()
        .any(|b| b.kind == BandKind::MoreBar && b.tag == 4 && b.rc == (opened.content_x, mb.1, 2, mb.3)));
    assert!(find_rc(&opened, 6).1 > find_rc(&closed, 6).1);
    assert!(opened.height > closed.height);
    assert_invariants(&closed, &cfg);
    assert_invariants(&opened, &cfg);
}

#[test]
fn advanced_fold_hides_all_descendants_when_closed() {
    let items_for = |open: bool| {
        vec![
            StackItem::Row(RowSpec::new(1).control(RowControl::Single(2))),
            StackItem::Advanced {
                header_btn: 10,
                open,
                children: vec![
                    StackItem::Row(
                        RowSpec::new(11)
                            .sub(12)
                            .more(13, 14, true)
                            .control(RowControl::Segment {
                                ids: vec![15, 16],
                                min_h: 28,
                                track_tag: 201,
                            })
                            .figure(FigureSlot {
                                tag: 301,
                                height: 72,
                                control_id: Some(17),
                            }),
                    ),
                    StackItem::Custom {
                        id: 18,
                        height: 40,
                        gap_after: 8,
                    },
                ],
            },
        ]
    };
    let cfg = LayoutConfig::for_pane(0, 620, 100);
    let measure = |_, _| (90, 24);

    let closed = layout(&items_for(false), &cfg, &measure);
    assert!(closed.placed.iter().any(|p| p.id == 10));
    for hidden_id in 11..=18 {
        assert!(closed.hidden.contains(&hidden_id), "missing hidden {hidden_id}");
        assert!(closed.placed.iter().all(|p| p.id != hidden_id));
    }

    let opened = layout(&items_for(true), &cfg, &measure);
    assert!(opened.hidden.is_empty());
    for visible_id in 10..=18 {
        assert!(opened.placed.iter().any(|p| p.id == visible_id));
    }
    assert!(opened.height > closed.height);
    assert_invariants(&closed, &cfg);
    assert_invariants(&opened, &cfg);
}

#[test]
fn realistic_page_invariants_across_widths_and_text_scales() {
    let items = vec![
        StackItem::Title(1),
        StackItem::State(2),
        StackItem::ModeBox {
            seg_ids: vec![10, 11, 12, 13],
            min_h: 36,
            track_tag: 900,
            desc_id: 14,
        },
        StackItem::Section(20),
        StackItem::Row(
            RowSpec::new(21)
                .sub(22)
                .more(23, 24, true)
                .control(RowControl::Single(25))
                .figure(FigureSlot {
                    tag: 901,
                    height: 84,
                    control_id: None,
                }),
        ),
        StackItem::Row(
            RowSpec::new(30)
                .sub(31)
                .control(RowControl::InlineGroup {
                    ids: vec![32, 33, 34],
                    gap: 8,
                })
                .warning(true),
        ),
        StackItem::InlineActions {
            ids: vec![40, 41, 42],
            gap: 8,
            min_h: 30,
            gap_after: 12,
        },
        StackItem::Advanced {
            header_btn: 50,
            open: true,
            children: vec![StackItem::Row(
                RowSpec::new(51)
                    .sub(52)
                    .control(RowControl::Segment {
                        ids: vec![53, 54, 55, 56],
                        min_h: 28,
                        track_tag: 902,
                    }),
            )],
        },
    ];

    for width in [420, 560, 640, 840, 1200] {
        for ts in [100, 150, 200, 225] {
            let cfg = LayoutConfig::for_pane(240, width, ts);
            let measure = |id: u16, avail_w: i32| {
                let scale = ts as i32;
                let line_h = (22 * scale + 50) / 100;
                match id {
                    1 => (260 * scale / 100, (32 * scale) / 100),
                    10..=13 => (85 * scale / 100, (36 * scale) / 100),
                    25 => (95 * scale / 100, (24 * scale) / 100),
                    32 | 33 | 34 | 40..=42 => (96 * scale / 100, (28 * scale) / 100),
                    53..=56 => (90 * scale / 100, (28 * scale) / 100),
                    _ => {
                        let chars_w = 340 * scale / 100;
                        let lines = ((chars_w + avail_w.max(80) - 1) / avail_w.max(80)).max(1);
                        (chars_w.min(avail_w), lines * line_h)
                    }
                }
            };

            let r1 = layout(&items, &cfg, &measure);
            let r2 = layout(&items, &cfg, &measure);
            assert_eq!(r1, r2, "non-deterministic layout for width={width} ts={ts}");
            assert_invariants(&r1, &cfg);
            let max_bottom = r1
                .placed
                .iter()
                .map(|p| p.rc.1 + p.rc.3)
                .max()
                .unwrap_or(0);
            assert!(
                r1.height >= max_bottom + PAD_BOTTOM,
                "height {} should cover max_bottom {} + pad {}",
                r1.height,
                max_bottom,
                PAD_BOTTOM
            );
        }
    }
}

#[test]
fn inline_group_and_segment_shrink_or_wrap_within_narrow_bounds() {
    let items = vec![
        StackItem::Row(RowSpec::new(1).control(RowControl::Segment {
            ids: vec![2, 3, 4, 5],
            min_h: 28,
            track_tag: 10,
        })),
        StackItem::Row(RowSpec::new(20).control(RowControl::InlineGroup {
            ids: vec![21, 22, 23],
            gap: 8,
        })),
    ];
    let cfg = LayoutConfig::for_pane(0, 320, 100);
    let res = layout(&items, &cfg, &|id, _| match id {
        2..=5 => (110, 28),
        21..=23 => (120, 28),
        _ => (180, 24),
    });
    assert!(res.stacked);
    assert_invariants(&res, &cfg);
    // InlineGroup wraps onto at least 2 lines inside narrow 260 px content_w.
    assert!(find_rc(&res, 23).1 > find_rc(&res, 21).1);
}

#[test]
fn height_equals_last_bottom_plus_bottom_padding_when_trailing_custom_or_figure() {
    let items = vec![
        StackItem::Title(1),
        StackItem::Custom {
            id: 2,
            height: 64,
            gap_after: 0,
        },
    ];
    let cfg = LayoutConfig::for_pane(0, 620, 100);
    let res = layout(&items, &cfg, &|_, _| (180, 28));
    let last = find_rc(&res, 2);
    assert_eq!(res.height, last.1 + last.3 + PAD_BOTTOM);
}

#[test]
fn rail_width_clamps_to_spec_bounds() {
    assert_eq!(rail_width(0), RAIL_MIN_W);
    assert_eq!(rail_width(120), RAIL_MIN_W);
    assert_eq!(rail_width(180), 244);
    assert_eq!(rail_width(260), RAIL_MAX_W);
    assert_eq!(rail_width(400), RAIL_MAX_W);
}

#[test]
fn skewed_segments_zero_figures_and_empty_groups_hold_invariants() {
    let items = vec![
        StackItem::Title(1),
        StackItem::Row(RowSpec::new(2).control(RowControl::Segment {
            ids: vec![3, 4, 5, 6],
            min_h: 28,
            track_tag: 11,
        })),
        StackItem::Row(RowSpec::new(7).control(RowControl::InlineGroup {
            ids: vec![],
            gap: 8,
        })),
        StackItem::InlineActions {
            ids: vec![],
            gap: 8,
            min_h: 30,
            gap_after: 16,
        },
        StackItem::Figure(FigureSlot {
            tag: 12,
            height: 0,
            control_id: Some(8),
        }),
        StackItem::Advanced {
            header_btn: 9,
            open: true,
            children: vec![],
        },
    ];
    let cfg = LayoutConfig::for_pane(0, 320, 100);
    let res = layout(&items, &cfg, &|id, _| match id {
        3 => (1000, 28),
        4..=6 => (1, 28),
        _ => (120, 24),
    });
    assert_invariants(&res, &cfg);
    assert_eq!(find_rc(&res, 8).3, 1);
    assert!(res.rules.iter().filter(|r| r.y >= find_rc(&res, 9).1).count() <= 1);
}

#[test]
fn icon_tile_badge_card_right_col_and_stack_control_hold_invariants() {
    let items = vec![
        StackItem::Row(
            RowSpec::new(1)
                .sub(2)
                .icon(101)
                .badge(201, 88),
        ),
        StackItem::Row(
            RowSpec::new(10)
                .sub(11)
                .card(true)
                .icon(102)
                .right_col(300)
                .control(RowControl::InlineGroup {
                    ids: vec![12, 13],
                    gap: 8,
                }),
        ),
        StackItem::Row(
            RowSpec::new(20)
                .stack_control(true)
                .control(RowControl::Segment {
                    ids: vec![21, 22, 23, 24],
                    min_h: 28,
                    track_tag: 300,
                }),
        ),
    ];

    for width in [420, 620, 840, 1200] {
        for ts in [100, 150, 200, 225] {
            let cfg = LayoutConfig::for_pane(240, width, ts);
            let measure = |id: u16, avail: i32| match id {
                12 | 13 => (120, 30),
                21..=24 => (90, 28),
                _ => (avail.min(220), 24),
            };
            let r1 = layout(&items, &cfg, &measure);
            let r2 = layout(&items, &cfg, &measure);
            assert_eq!(r1, r2);
            assert_invariants(&r1, &cfg);

            let icons: Vec<_> = r1.bands.iter().filter(|b| b.kind == BandKind::IconTile).collect();
            let badges: Vec<_> = r1.bands.iter().filter(|b| b.kind == BandKind::Badge).collect();
            let cards: Vec<_> = r1.bands.iter().filter(|b| b.kind == BandKind::Card).collect();
            assert_eq!(icons.len(), 2);
            assert_eq!(badges.len(), 1);
            assert_eq!(cards.len(), 1);

            // Row 1 title must sit strictly right of its leading icon tile, never overlapping the badge.
            let t1 = find_rc(&r1, 1);
            assert!(!overlaps(t1, icons[0].rc));
            assert!(!overlaps(t1, badges[0].rc));
            assert!(t1.0 >= icons[0].rc.0 + icons[0].rc.2);

            // Row 2 card encloses its icon and inline buttons completely.
            assert!(!overlaps(icons[1].rc, find_rc(&r1, 10)));
            assert!(!overlaps(icons[1].rc, find_rc(&r1, 12)));
            assert!(!overlaps(find_rc(&r1, 10), find_rc(&r1, 12)));

            // Row 3 with `stack_control(true)` always places segment beneath label at full content width.
            let t20 = find_rc(&r1, 20);
            let seg21 = find_rc(&r1, 21);
            assert!(seg21.1 > t20.1 + t20.3);
        }
    }

    // At 620 px pane (content_w=560) and 100% scale, InlineGroup [120, 120] + gap 8 = 248 fits on one line inside right_col(300).
    let wide = layout(&items, &LayoutConfig::for_pane(240, 620, 100), &|id, _| match id {
        12 | 13 => (120, 30),
        21..=24 => (90, 28),
        _ => (200, 24),
    });
    assert_eq!(find_rc(&wide, 12).1, find_rc(&wide, 13).1);
}

#[test]
fn scroll_target_for_band_covers_visible_above_below_and_oversized() {
    use righttype::ui_layout::scroll_target_for_band;

    // Already completely visible with margin.
    assert_eq!(scroll_target_for_band(100, 260, 0, 500, 24), None);
    // Above the viewport top.
    assert_eq!(scroll_target_for_band(120, 220, 200, 500, 24), Some(96));
    // Below the viewport bottom.
    assert_eq!(scroll_target_for_band(420, 580, 0, 500, 24), Some(104));
    // Taller than the viewport: align top with margin.
    assert_eq!(scroll_target_for_band(300, 900, 0, 500, 24), Some(276));
}

#[test]
fn clip_ltrb_clips_overlap_and_rejects_disjoint() {
    use righttype::ui_layout::clip_ltrb;

    assert_eq!(
        clip_ltrb((80, 120, 420, 620), (100, 100, 400, 500)),
        Some((100, 120, 400, 500))
    );
    assert_eq!(clip_ltrb((0, 0, 50, 50), (100, 100, 400, 500)), None);
    assert_eq!(clip_ltrb((100, 500, 200, 600), (100, 100, 400, 500)), None);
}
