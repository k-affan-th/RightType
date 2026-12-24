//! Pure OS-free stack layout engine for scrollable panes and stacked forms.
//!
//! Nothing inside this module calls Win32 or GDI; text and intrinsic control
//! sizes are supplied via a `measure(id, available_width_96) -> (w, h)`
//! closure so every layout invariant can be exhaustively unit-tested headless.

use crate::theme::type_scale;

/// Rectangle in 96-DPI logical pixels: `(x, y, width, height)`.
pub type Rect96 = (i32, i32, i32, i32);

pub const PAD_LEFT: i32 = 32;
pub const PAD_RIGHT: i32 = 28;
pub const PAD_TOP: i32 = 22;
pub const PAD_BOTTOM: i32 = 40;
pub const MAX_CONTENT_W: i32 = 700;

pub const COL_GAP: i32 = 24;
pub const RIGHT_COL_BASE: i32 = 240;
pub const STACK_TEXT_MIN: i32 = 230;

pub const MIN_ROW_H: i32 = 56;
pub const ROW_PAD_TOP: i32 = 10;
pub const ROW_PAD_BOTTOM: i32 = 14;
pub const TITLE_MIN_H_BASE: i32 = 30;
pub const STACK_CTL_GAP: i32 = 8;
pub const SUB_GAP: i32 = 2;
pub const MORE_BTN_GAP: i32 = 4;
pub const MORE_BTN_MIN_H: i32 = 24;
pub const MORE_BODY_GAP: i32 = 6;
pub const MORE_INDENT: i32 = 12;

pub const SECTION_TOP_GAP: i32 = 24;
pub const SECTION_RULE_GAP: i32 = 4;
pub const FIGURE_GAP: i32 = 10;
pub const WARN_PAD_X: i32 = 14;
pub const WARN_PAD_Y: i32 = 10;
pub const WARN_OUTER_GAP: i32 = 6;
pub const CARD_PAD_X: i32 = 14;
pub const CARD_PAD_Y: i32 = 12;
pub const CARD_OUTER_GAP: i32 = 6;
pub const ICON_TILE_BASE: i32 = 34;
pub const ICON_TILE_GAP: i32 = 12;
pub const ADV_HEADER_MIN_H: i32 = 44;
pub const SEG_PAD: i32 = 2;
pub const SEG_MIN_OPT_W: i32 = 44;

pub const RAIL_MIN_W: i32 = 216;
pub const RAIL_MAX_W: i32 = 300;
pub const RAIL_PAD_EXTRA: i32 = 64;

/// Scale a 96-DPI base dimension by the clamped accessibility text scale (`100..=225`).
#[inline]
pub fn scale_text(base: i32, text_scale: u32) -> i32 {
    let ts = type_scale::clamp_text_scale(text_scale) as i32;
    if base >= 0 {
        (base * ts + 50) / 100
    } else {
        (base * ts - 50) / 100
    }
}

/// Compute navigation rail width clamped between `216` and `300` (96-DPI px).
#[inline]
pub fn rail_width(widest_nav_label_w: i32) -> i32 {
    (widest_nav_label_w.max(0) + RAIL_PAD_EXTRA).clamp(RAIL_MIN_W, RAIL_MAX_W)
}

/// Layout parameters for one pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutConfig {
    pub origin_x: i32,
    pub pane_width: i32,
    pub text_scale: u32,
    pub pad_left: i32,
    pub pad_right: i32,
    pub pad_top: i32,
    pub pad_bottom: i32,
    pub max_content_w: i32,
    pub right_col_base: i32,
    pub col_gap: i32,
    pub stack_text_min: i32,
}

impl LayoutConfig {
    pub fn for_pane(origin_x: i32, pane_width: i32, text_scale: u32) -> Self {
        Self {
            origin_x,
            pane_width,
            text_scale: type_scale::clamp_text_scale(text_scale),
            pad_left: PAD_LEFT,
            pad_right: PAD_RIGHT,
            pad_top: PAD_TOP,
            pad_bottom: PAD_BOTTOM,
            max_content_w: MAX_CONTENT_W,
            right_col_base: RIGHT_COL_BASE,
            col_gap: COL_GAP,
            stack_text_min: STACK_TEXT_MIN,
        }
    }
}

/// Decorative or structural band emitted by the layout pass for custom painting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandKind {
    /// 2 px vertical hairline left of an expanded "More" paragraph.
    MoreBar,
    /// Rounded attention fill behind a warning row.
    Warning,
    /// Rounded subtle card (`bg` fill + 1 px hairline border) behind an informational/summary row.
    Card,
    /// Leading rounded 34x34 icon tile (`tag` identifies icon + tone).
    IconTile,
    /// Right-aligned pill status badge (`tag` identifies label + tone).
    Badge,
    /// Rounded `bg` band holding a visual Figure (`tag` identifies the figure spec).
    Figure,
    /// Segmented control outer box behind radio buttons.
    SegmentTrack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Band {
    pub kind: BandKind,
    pub rc: Rect96,
    pub tag: u16,
}

/// Horizontal 1 px hairline divider in 96-DPI coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleLine {
    pub x: i32,
    pub y: i32,
    pub w: i32,
}

/// Computed rectangle for one Win32 child control ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub id: u16,
    pub rc: Rect96,
}

/// Right-hand (or stacked) control attached to a [`RowSpec`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowControl {
    Single(u16),
    Segment {
        ids: Vec<u16>,
        /// Base height at 100% text scale (e.g. 28 for normal, 36 for mode picker).
        min_h: i32,
        track_tag: u16,
    },
    InlineGroup {
        ids: Vec<u16>,
        gap: i32,
    },
}

/// A full-width Figure band slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FigureSlot {
    pub tag: u16,
    pub height: i32,
    pub control_id: Option<u16>,
}

/// Specification for one settings/form row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowSpec {
    pub title: u16,
    pub sub: Option<u16>,
    pub more_btn: Option<u16>,
    pub more_body: Option<u16>,
    pub more_open: bool,
    pub control: Option<RowControl>,
    pub figure: Option<FigureSlot>,
    pub warning: bool,
    pub card: bool,
    pub icon_tag: Option<u16>,
    pub badge_tag: Option<u16>,
    pub badge_w: i32,
    pub right_col_min: Option<i32>,
    pub stack_control: bool,
    pub divider: bool,
}

impl RowSpec {
    pub fn new(title: u16) -> Self {
        Self {
            title,
            sub: None,
            more_btn: None,
            more_body: None,
            more_open: false,
            control: None,
            figure: None,
            warning: false,
            card: false,
            icon_tag: None,
            badge_tag: None,
            badge_w: 84,
            right_col_min: None,
            stack_control: false,
            divider: true,
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn sub(mut self, id: u16) -> Self {
        self.sub = Some(id);
        self
    }

    pub fn more(mut self, btn_id: u16, body_id: u16, open: bool) -> Self {
        self.more_btn = Some(btn_id);
        self.more_body = Some(body_id);
        self.more_open = open;
        self
    }

    pub fn control(mut self, ctl: RowControl) -> Self {
        self.control = Some(ctl);
        self
    }

    pub fn figure(mut self, slot: FigureSlot) -> Self {
        self.figure = Some(slot);
        self
    }

    pub fn warning(mut self, on: bool) -> Self {
        self.warning = on;
        self
    }

    pub fn card(mut self, on: bool) -> Self {
        self.card = on;
        if on {
            self.divider = false;
        }
        self
    }

    pub fn icon(mut self, tag: u16) -> Self {
        self.icon_tag = Some(tag);
        self
    }

    pub fn badge(mut self, tag: u16, width: i32) -> Self {
        self.badge_tag = Some(tag);
        self.badge_w = width;
        self
    }

    pub fn right_col(mut self, width: i32) -> Self {
        self.right_col_min = Some(width);
        self
    }

    pub fn stack_control(mut self, on: bool) -> Self {
        self.stack_control = on;
        self
    }

    pub fn divider(mut self, on: bool) -> Self {
        self.divider = on;
        self
    }
}

/// Vertical stack node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StackItem {
    Title(u16),
    State(u16),
    Lead(u16),
    Section(u16),
    ModeBox {
        seg_ids: Vec<u16>,
        min_h: i32,
        track_tag: u16,
        desc_id: u16,
    },
    Row(RowSpec),
    Figure(FigureSlot),
    Advanced {
        header_btn: u16,
        open: bool,
        children: Vec<StackItem>,
    },
    Custom {
        id: u16,
        height: i32,
        gap_after: i32,
    },
    InlineActions {
        ids: Vec<u16>,
        gap: i32,
        min_h: i32,
        gap_after: i32,
    },
    Gap(i32),
}

/// Complete output of [`layout`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutResult {
    pub placed: Vec<Placed>,
    pub hidden: Vec<u16>,
    pub rules: Vec<RuleLine>,
    pub bands: Vec<Band>,
    pub height: i32,
    pub stacked: bool,
    pub content_x: i32,
    pub content_w: i32,
}

struct State<'a> {
    cfg: &'a LayoutConfig,
    measure: &'a dyn Fn(u16, i32) -> (i32, i32),
    content_x: i32,
    content_w: i32,
    right_col: i32,
    stacked: bool,
    y: i32,
    placed: Vec<Placed>,
    hidden: Vec<u16>,
    rules: Vec<RuleLine>,
    bands: Vec<Band>,
}

/// Pure deterministic page stack layout in 96-DPI coordinates.
pub fn layout(
    items: &[StackItem],
    cfg: &LayoutConfig,
    measure: &dyn Fn(u16, i32) -> (i32, i32),
) -> LayoutResult {
    let ts = type_scale::clamp_text_scale(cfg.text_scale);
    let content_x = cfg.origin_x + cfg.pad_left;
    let avail_pane = (cfg.pane_width - cfg.pad_left - cfg.pad_right).max(120);
    let content_w = avail_pane.min(cfg.max_content_w.max(120));
    let right_col = scale_text(cfg.right_col_base, ts);
    let text_col_at_width = content_w - cfg.col_gap - right_col;
    let stacked = right_col >= content_w || text_col_at_width < cfg.stack_text_min;

    let mut st = State {
        cfg,
        measure,
        content_x,
        content_w,
        right_col,
        stacked,
        y: cfg.pad_top,
        placed: Vec::new(),
        hidden: Vec::new(),
        rules: Vec::new(),
        bands: Vec::new(),
    };

    st.walk(items);

    LayoutResult {
        placed: st.placed,
        hidden: st.hidden,
        rules: st.rules,
        bands: st.bands,
        height: st.y + cfg.pad_bottom,
        stacked,
        content_x,
        content_w,
    }
}

impl<'a> State<'a> {
    fn walk(&mut self, items: &[StackItem]) {
        let ts = self.cfg.text_scale;
        for item in items {
            match item {
                StackItem::Title(id) => {
                    let h = (self.measure)(*id, self.content_w)
                        .1
                        .max(scale_text(28, ts));
                    self.placed.push(Placed {
                        id: *id,
                        rc: (self.content_x, self.y, self.content_w, h),
                    });
                    self.y += h + 4;
                }
                StackItem::State(id) => {
                    let h = (self.measure)(*id, self.content_w)
                        .1
                        .max(scale_text(22, ts));
                    self.placed.push(Placed {
                        id: *id,
                        rc: (self.content_x, self.y, self.content_w, h),
                    });
                    self.y += h + 4;
                }
                StackItem::Lead(id) => {
                    let h = (self.measure)(*id, self.content_w)
                        .1
                        .max(scale_text(20, ts));
                    self.placed.push(Placed {
                        id: *id,
                        rc: (self.content_x, self.y, self.content_w, h),
                    });
                    self.y += h + 8;
                }
                StackItem::Section(id) => {
                    if self.y > self.cfg.pad_top {
                        self.y += SECTION_TOP_GAP;
                    }
                    let h = (self.measure)(*id, self.content_w)
                        .1
                        .max(scale_text(20, ts));
                    self.placed.push(Placed {
                        id: *id,
                        rc: (self.content_x, self.y, self.content_w, h),
                    });
                    self.y += h + SECTION_RULE_GAP;
                    self.rules.push(RuleLine {
                        x: self.content_x,
                        y: self.y,
                        w: self.content_w,
                    });
                }
                StackItem::ModeBox {
                    seg_ids,
                    min_h,
                    track_tag,
                    desc_id,
                } => {
                    self.y += 14;
                    let expand_equal = seg_ids.len() <= 3;
                    let bottom = self.place_segment(
                        seg_ids,
                        *min_h,
                        *track_tag,
                        self.content_x,
                        self.y,
                        self.content_w,
                        false,
                        expand_equal,
                    );
                    self.y = bottom + 10;
                    let dh = (self.measure)(*desc_id, self.content_w)
                        .1
                        .max(scale_text(20, ts));
                    self.placed.push(Placed {
                        id: *desc_id,
                        rc: (self.content_x, self.y, self.content_w, dh),
                    });
                    self.y += dh + 16;
                    self.rules.push(RuleLine {
                        x: self.content_x,
                        y: self.y,
                        w: self.content_w,
                    });
                }
                StackItem::Row(spec) => self.layout_row(spec),
                StackItem::Figure(slot) => {
                    let fh = slot.height.max(1);
                    self.y += FIGURE_GAP;
                    let rc = (self.content_x, self.y, self.content_w, fh);
                    self.bands.push(Band {
                        kind: BandKind::Figure,
                        rc,
                        tag: slot.tag,
                    });
                    if let Some(cid) = slot.control_id {
                        self.placed.push(Placed { id: cid, rc });
                    }
                    self.y += fh + FIGURE_GAP;
                }
                StackItem::Advanced {
                    header_btn,
                    open,
                    children,
                } => {
                    if self.y > self.cfg.pad_top {
                        self.y += SECTION_TOP_GAP;
                    }
                    self.rules.push(RuleLine {
                        x: self.content_x,
                        y: self.y,
                        w: self.content_w,
                    });
                    let hh = (self.measure)(*header_btn, self.content_w)
                        .1
                        .max(scale_text(ADV_HEADER_MIN_H, ts));
                    self.placed.push(Placed {
                        id: *header_btn,
                        rc: (self.content_x, self.y, self.content_w, hh),
                    });
                    self.y += hh;
                    if *open {
                        if !children.is_empty() {
                            self.rules.push(RuleLine {
                                x: self.content_x,
                                y: self.y,
                                w: self.content_w,
                            });
                            self.walk(children);
                        }
                    } else {
                        collect_hidden(children, &mut self.hidden);
                    }
                }
                StackItem::Custom {
                    id,
                    height,
                    gap_after,
                } => {
                    let h = if *height > 0 {
                        *height
                    } else {
                        (self.measure)(*id, self.content_w).1.max(24)
                    };
                    self.placed.push(Placed {
                        id: *id,
                        rc: (self.content_x, self.y, self.content_w, h),
                    });
                    self.y += h + *gap_after;
                }
                StackItem::InlineActions {
                    ids,
                    gap,
                    min_h,
                    gap_after,
                } => {
                    if !ids.is_empty() {
                        let bottom = self.place_inline_flow(
                            ids,
                            *gap,
                            *min_h,
                            self.content_x,
                            self.y,
                            self.content_w,
                            false,
                        );
                        self.y = bottom + *gap_after;
                    }
                }
                StackItem::Gap(g) => {
                    self.y += *g;
                }
            }
        }
    }

    fn layout_row(&mut self, spec: &RowSpec) {
        let ts = self.cfg.text_scale;
        if spec.warning {
            self.y += WARN_OUTER_GAP;
        } else if spec.card {
            self.y += CARD_OUTER_GAP;
        }
        let row_top = self.y;
        let pad_x = if spec.warning {
            WARN_PAD_X
        } else if spec.card {
            CARD_PAD_X
        } else {
            0
        };
        let pad_top = if spec.warning {
            WARN_PAD_Y
        } else if spec.card {
            CARD_PAD_Y
        } else {
            ROW_PAD_TOP
        };
        let pad_bottom = if spec.warning {
            WARN_PAD_Y
        } else if spec.card {
            CARD_PAD_Y
        } else {
            ROW_PAD_BOTTOM
        };
        let row_x = self.content_x + pad_x;
        let row_w = (self.content_w - 2 * pad_x).max(80);

        let has_icon = spec.icon_tag.is_some();
        let icon_sz = if has_icon {
            scale_text(ICON_TILE_BASE, ts).clamp(32, 42)
        } else {
            0
        };
        let icon_reserve = if has_icon {
            icon_sz + ICON_TILE_GAP
        } else {
            0
        };
        let text_x = row_x + icon_reserve;
        let text_max_w = (row_w - icon_reserve).max(80);

        let has_ctl = spec.control.is_some();
        let has_badge = !has_ctl && spec.badge_tag.is_some();

        let row_rcol = if has_ctl {
            let mut eff = self.right_col;
            if let Some(req) = spec.right_col_min {
                let req_scaled = scale_text(req, ts);
                let max_fit = text_max_w - self.cfg.col_gap - 160;
                if max_fit >= self.right_col {
                    eff = req_scaled.max(self.right_col).min(max_fit);
                }
            }
            eff
        } else if has_badge {
            scale_text(spec.badge_w.max(56), ts).min(text_max_w / 2)
        } else {
            0
        };

        let row_stacked = if has_ctl && spec.stack_control {
            true
        } else if has_ctl || has_badge {
            self.stacked || (text_max_w - self.cfg.col_gap - row_rcol) < 80
        } else {
            false
        };
        let text_w = if row_stacked || (!has_ctl && !has_badge) {
            text_max_w
        } else {
            (text_max_w - self.cfg.col_gap - row_rcol).max(80)
        };

        let inner_top = row_top + pad_top;
        let (_, raw_th) = (self.measure)(spec.title, text_w);
        let th = raw_th.max(scale_text(18, ts));
        let mut title_slot_h = if (has_ctl || has_badge) && !row_stacked {
            th.max(scale_text(TITLE_MIN_H_BASE, ts))
        } else {
            th
        };
        if has_icon && spec.sub.is_none() && spec.more_btn.is_none() {
            title_slot_h = title_slot_h.max(icon_sz);
        }
        let title_y = inner_top + (title_slot_h - th).max(0) / 2;
        self.placed.push(Placed {
            id: spec.title,
            rc: (text_x, title_y, text_w, th),
        });
        let mut text_bottom = inner_top + title_slot_h;

        if let Some(sub_id) = spec.sub {
            let sub_y = text_bottom + SUB_GAP;
            let sh = (self.measure)(sub_id, text_w)
                .1
                .max(scale_text(18, ts));
            self.placed.push(Placed {
                id: sub_id,
                rc: (text_x, sub_y, text_w, sh),
            });
            text_bottom = sub_y + sh;
        }
        let block_h = (text_bottom - inner_top).max(icon_sz);

        if let Some(btn_id) = spec.more_btn {
            let btn_y = text_bottom + MORE_BTN_GAP;
            let (mw, mh) = (self.measure)(btn_id, text_w);
            let bw = mw.max(scale_text(44, ts)).min(text_w);
            let bh = mh.max(MORE_BTN_MIN_H);
            self.placed.push(Placed {
                id: btn_id,
                rc: (text_x, btn_y, bw, bh),
            });
            text_bottom = btn_y + bh;
        }

        if let Some(mb_id) = spec.more_body {
            if spec.more_open {
                let mb_x = text_x + MORE_INDENT;
                let mb_w = (text_w - MORE_INDENT).max(40);
                let mb_y = text_bottom + MORE_BODY_GAP;
                let mh = (self.measure)(mb_id, mb_w)
                    .1
                    .max(scale_text(18, ts));
                self.placed.push(Placed {
                    id: mb_id,
                    rc: (mb_x, mb_y, mb_w, mh),
                });
                self.bands.push(Band {
                    kind: BandKind::MoreBar,
                    rc: (text_x, mb_y, 2, mh),
                    tag: mb_id,
                });
                text_bottom = mb_y + mh;
            } else {
                self.hidden.push(mb_id);
            }
        }

        if let Some(itag) = spec.icon_tag {
            let tile_y = inner_top + ((block_h - icon_sz) / 2).clamp(0, scale_text(8, ts));
            self.bands.push(Band {
                kind: BandKind::IconTile,
                rc: (row_x, tile_y, icon_sz, icon_sz),
                tag: itag,
            });
            text_bottom = text_bottom.max(tile_y + icon_sz);
        }

        let ctl_bottom = match &spec.control {
            None => {
                if let Some(btag) = spec.badge_tag {
                    let bh = scale_text(22, ts).max(22);
                    if row_stacked {
                        let by = text_bottom + STACK_CTL_GAP;
                        self.bands.push(Band {
                            kind: BandKind::Badge,
                            rc: (text_x, by, row_rcol.min(text_max_w), bh),
                            tag: btag,
                        });
                        by + bh
                    } else {
                        let bx = row_x + row_w - row_rcol;
                        let by = inner_top + (title_slot_h.max(bh) - bh) / 2;
                        self.bands.push(Band {
                            kind: BandKind::Badge,
                            rc: (bx, by, row_rcol, bh),
                            tag: btag,
                        });
                        by + bh
                    }
                } else {
                    text_bottom
                }
            }
            Some(RowControl::Segment { ids, .. }) | Some(RowControl::InlineGroup { ids, .. })
                if ids.is_empty() =>
            {
                text_bottom
            }
            Some(ctl) => {
                let (ctl_x, ctl_y, ctl_avail_w, align_right) = if row_stacked {
                    (row_x, text_bottom + STACK_CTL_GAP, row_w, false)
                } else {
                    let rw = row_rcol
                        .min(row_w - icon_reserve - text_w - self.cfg.col_gap)
                        .max(80);
                    (row_x + row_w - rw, inner_top, rw, true)
                };
                match ctl {
                    RowControl::Single(id) => {
                        let (mw, mh) = (self.measure)(*id, ctl_avail_w);
                        let cw = mw.clamp(24, ctl_avail_w);
                        let ch = mh.max(scale_text(TITLE_MIN_H_BASE, ts).max(24));
                        let cx = if align_right {
                            ctl_x + ctl_avail_w - cw
                        } else {
                            ctl_x
                        };
                        self.placed.push(Placed {
                            id: *id,
                            rc: (cx, ctl_y, cw, ch),
                        });
                        ctl_y + ch
                    }
                    RowControl::Segment {
                        ids,
                        min_h,
                        track_tag,
                    } => self.place_segment(
                        ids,
                        *min_h,
                        *track_tag,
                        ctl_x,
                        ctl_y,
                        ctl_avail_w,
                        align_right,
                        false,
                    ),
                    RowControl::InlineGroup { ids, gap } => {
                        self.place_inline_flow(ids, *gap, 24, ctl_x, ctl_y, ctl_avail_w, align_right)
                    }
                }
            }
        };

        let body_bottom = text_bottom.max(ctl_bottom);
        let after_fig = if let Some(fig) = &spec.figure {
            let fh = fig.height.max(1);
            let fy = body_bottom + FIGURE_GAP;
            let rc = (row_x, fy, row_w, fh);
            self.bands.push(Band {
                kind: BandKind::Figure,
                rc,
                tag: fig.tag,
            });
            if let Some(cid) = fig.control_id {
                self.placed.push(Placed { id: cid, rc });
            }
            fy + fh
        } else {
            body_bottom
        };

        let natural_bottom = after_fig + pad_bottom;
        let row_bottom = if spec.figure.is_none() && !spec.warning && !spec.card {
            natural_bottom.max(row_top + MIN_ROW_H)
        } else {
            natural_bottom
        };

        if spec.warning {
            self.bands.push(Band {
                kind: BandKind::Warning,
                rc: (self.content_x, row_top, self.content_w, row_bottom - row_top),
                tag: spec.title,
            });
            self.y = row_bottom + WARN_OUTER_GAP;
        } else if spec.card {
            self.bands.push(Band {
                kind: BandKind::Card,
                rc: (self.content_x, row_top, self.content_w, row_bottom - row_top),
                tag: spec.title,
            });
            self.y = row_bottom + CARD_OUTER_GAP;
        } else {
            self.y = row_bottom;
            if spec.divider {
                self.rules.push(RuleLine {
                    x: self.content_x,
                    y: self.y,
                    w: self.content_w,
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn place_segment(
        &mut self,
        ids: &[u16],
        min_h_base: i32,
        track_tag: u16,
        area_x: i32,
        area_y: i32,
        area_w: i32,
        align_right: bool,
        expand_equal: bool,
    ) -> i32 {
        if ids.is_empty() {
            return area_y;
        }
        let ts = self.cfg.text_scale;
        let opt_min_h = scale_text(min_h_base, ts).max(24);
        let mut widths = Vec::with_capacity(ids.len());
        let mut opt_h = opt_min_h;
        for &id in ids {
            let (mw, mh) = (self.measure)(id, area_w);
            widths.push(mw.max(SEG_MIN_OPT_W));
            opt_h = opt_h.max(mh);
        }
        let inner_max = (area_w - 2 * SEG_PAD).max(ids.len() as i32);
        if expand_equal {
            let count = ids.len() as i32;
            let each = inner_max / count;
            let rem = inner_max % count;
            for (i, w) in widths.iter_mut().enumerate() {
                *w = each + if (i as i32) < rem { 1 } else { 0 };
            }
        } else {
            let sum: i32 = widths.iter().sum();
            if sum > inner_max && sum > 0 {
                let mut total = 0i32;
                let n = ids.len();
                for (i, w) in widths.iter_mut().enumerate() {
                    let remaining_after = (n - 1 - i) as i32;
                    if i + 1 == n {
                        *w = (inner_max - total).max(1);
                    } else {
                        let max_for_this = (inner_max - total - remaining_after).max(1);
                        let scaled =
                            ((*w as i64 * inner_max as i64) / sum as i64).clamp(1, max_for_this as i64) as i32;
                        *w = scaled;
                        total += scaled;
                    }
                }
            }
        }
        let inner_w: i32 = widths.iter().sum();
        let track_w = (inner_w + 2 * SEG_PAD).min(area_w);
        let track_h = opt_h + 2 * SEG_PAD;
        let track_x = if align_right {
            area_x + area_w - track_w
        } else {
            area_x
        };
        self.bands.push(Band {
            kind: BandKind::SegmentTrack,
            rc: (track_x, area_y, track_w, track_h),
            tag: track_tag,
        });
        let mut x = track_x + SEG_PAD;
        for (&id, w) in ids.iter().zip(widths) {
            self.placed.push(Placed {
                id,
                rc: (x, area_y + SEG_PAD, w, opt_h),
            });
            x += w;
        }
        area_y + track_h
    }

    #[allow(clippy::too_many_arguments)]
    fn place_inline_flow(
        &mut self,
        ids: &[u16],
        gap: i32,
        min_h_base: i32,
        area_x: i32,
        area_y: i32,
        area_w: i32,
        align_right: bool,
    ) -> i32 {
        if ids.is_empty() {
            return area_y;
        }
        let ts = self.cfg.text_scale;
        let min_h = scale_text(min_h_base, ts).max(20);
        let measured: Vec<(u16, i32, i32)> = ids
            .iter()
            .map(|&id| {
                let (mw, mh) = (self.measure)(id, area_w);
                (id, mw.clamp(24, area_w), mh.max(min_h))
            })
            .collect();

        type InlineLine = (Vec<(u16, i32, i32)>, i32, i32);
        let mut lines: Vec<InlineLine> = Vec::new();
        let mut cur: Vec<(u16, i32, i32)> = Vec::new();
        let mut cur_w = 0i32;
        let mut cur_h = 0i32;
        for (id, w, h) in measured {
            let need = if cur.is_empty() { w } else { cur_w + gap + w };
            if !cur.is_empty() && need > area_w {
                lines.push((cur, cur_w, cur_h));
                cur = vec![(id, w, h)];
                cur_w = w;
                cur_h = h;
            } else {
                cur_w = need;
                cur_h = cur_h.max(h);
                cur.push((id, w, h));
            }
        }
        if !cur.is_empty() {
            lines.push((cur, cur_w, cur_h));
        }

        let mut y = area_y;
        let last = lines.len();
        for (idx, (line, line_w, line_h)) in lines.into_iter().enumerate() {
            let mut x = if align_right {
                area_x + area_w - line_w
            } else {
                area_x
            };
            for (id, w, h) in line {
                let iy = y + (line_h - h).max(0) / 2;
                self.placed.push(Placed {
                    id,
                    rc: (x, iy, w, h),
                });
                x += w + gap;
            }
            y += line_h;
            if idx + 1 < last {
                y += 6;
            }
        }
        y
    }
}

fn collect_hidden(items: &[StackItem], out: &mut Vec<u16>) {
    for item in items {
        match item {
            StackItem::Title(id)
            | StackItem::State(id)
            | StackItem::Lead(id)
            | StackItem::Section(id)
            | StackItem::Custom { id, .. } => out.push(*id),
            StackItem::ModeBox {
                seg_ids, desc_id, ..
            } => {
                out.extend(seg_ids.iter().copied());
                out.push(*desc_id);
            }
            StackItem::Row(spec) => {
                out.push(spec.title);
                if let Some(id) = spec.sub {
                    out.push(id);
                }
                if let Some(id) = spec.more_btn {
                    out.push(id);
                }
                if let Some(id) = spec.more_body {
                    out.push(id);
                }
                if let Some(ctl) = &spec.control {
                    match ctl {
                        RowControl::Single(id) => out.push(*id),
                        RowControl::Segment { ids, .. }
                        | RowControl::InlineGroup { ids, .. } => {
                            out.extend(ids.iter().copied());
                        }
                    }
                }
                if let Some(fig) = &spec.figure {
                    if let Some(cid) = fig.control_id {
                        out.push(cid);
                    }
                }
            }
            StackItem::Figure(slot) => {
                if let Some(cid) = slot.control_id {
                    out.push(cid);
                }
            }
            StackItem::Advanced {
                header_btn,
                children,
                ..
            } => {
                out.push(*header_btn);
                collect_hidden(children, out);
            }
            StackItem::InlineActions { ids, .. } => out.extend(ids.iter().copied()),
            StackItem::Gap(_) => {}
        }
    }
}

/// Compute the target scroll offset needed to show `[band_top, band_bottom]`
/// within a viewport of height `view_h` currently scrolled to `view_top`,
/// leaving `margin` padding around the band. Returns `None` if already visible.
pub fn scroll_target_for_band(
    band_top: i32,
    band_bottom: i32,
    view_top: i32,
    view_h: i32,
    margin: i32,
) -> Option<i32> {
    let band_h = (band_bottom - band_top).max(0);
    let m = margin.max(0);
    if band_h + 2 * m >= view_h {
        Some(band_top - m)
    } else if band_top - m < view_top {
        Some(band_top - m)
    } else if band_bottom + m > view_top + view_h {
        Some(band_bottom + m - view_h)
    } else {
        None
    }
}

/// Clip axis-aligned rectangle `(left, top, right, bottom)` to `bounds`.
/// Returns `None` when the intersection is empty.
pub fn clip_ltrb(
    rc: (i32, i32, i32, i32),
    bounds: (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let left = rc.0.max(bounds.0);
    let top = rc.1.max(bounds.1);
    let right = rc.2.min(bounds.2);
    let bottom = rc.3.min(bounds.3);
    (right > left && bottom > top).then_some((left, top, right, bottom))
}
