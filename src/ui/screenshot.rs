use crate::ui::draw::{
    draw_shadow_rounded_rect, fill_rect, fill_rounded_rect, stroke_rounded_rect, theme,
    TextRenderer,
};
use crate::ui::overview::RectF;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenshotTool {
    Select,
    Ocr,
    Pen,
    Arrow,
    Rect,
    Highlighter,
}

#[derive(Debug, Clone)]
pub enum AnnotationKind {
    Stroke(Vec<(f32, f32)>),
    Arrow { from: (f32, f32), to: (f32, f32) },
    Rect { from: (f32, f32), to: (f32, f32) },
    Highlight(Vec<(f32, f32)>),
}

#[derive(Debug, Clone)]
pub struct Annotation {
    pub kind: AnnotationKind,
    pub color: Color,
    pub stroke_w: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarHit {
    DragHandle,
    Tool(ScreenshotTool),
    Color(usize),
    Undo,
    Clear,
}

impl ToolbarHit {
    pub fn tooltip(self) -> &'static str {
        match self {
            ToolbarHit::DragHandle => "Переместить панель",
            ToolbarHit::Tool(ScreenshotTool::Select) => "Выделить область (1)",
            ToolbarHit::Tool(ScreenshotTool::Ocr) => "Распознать текст — OCR (T)",
            ToolbarHit::Tool(ScreenshotTool::Pen) => "Перо (2)",
            ToolbarHit::Tool(ScreenshotTool::Arrow) => "Стрелка (3)",
            ToolbarHit::Tool(ScreenshotTool::Rect) => "Рамка (4)",
            ToolbarHit::Tool(ScreenshotTool::Highlighter) => "Маркер (5)",
            ToolbarHit::Color(0) => "Красный",
            ToolbarHit::Color(1) => "Жёлтый",
            ToolbarHit::Color(2) => "Синий",
            ToolbarHit::Color(3) => "Зелёный",
            ToolbarHit::Color(_) => "Белый",
            ToolbarHit::Undo => "Отменить (Ctrl+Z)",
            ToolbarHit::Clear => "Очистить рисунки",
        }
    }
}

pub const PALETTE: [(u8, u8, u8); 5] = [
    (255, 77, 90),   // red
    (255, 212, 59),  // yellow
    (91, 156, 246),  // blue
    (76, 217, 100),  // green
    (255, 255, 255), // white
];

pub struct ScreenshotState {
    pub frozen: Pixmap,
    pub tool: ScreenshotTool,
    pub color_idx: usize,
    pub stroke_w: f32,
    pub annotations: Vec<Annotation>,
    pub in_progress: Option<Annotation>,
    pub dragging: bool,
    pub start: Option<(f32, f32)>,
    pub current: Option<(f32, f32)>,
    pub hover_toolbar: Option<ToolbarHit>,
    pub toolbar_hits: Vec<(RectF, ToolbarHit)>,
    pub toolbar_rect: Option<RectF>,
    pub toolbar_pos: Option<(f32, f32)>,
    pub dragging_toolbar: bool,
    pub toolbar_drag_offset: (f32, f32),
    cached_size: (u32, u32),
    cached_committed: Option<Pixmap>,
    cached_dim_select: Option<Pixmap>,
    cached_dim_ocr: Option<Pixmap>,
    committed_dirty: bool,
    dim_dirty: bool,
}

impl ScreenshotState {
    pub fn new(frozen: Pixmap, initial_tool: ScreenshotTool) -> Self {
        Self {
            frozen,
            tool: initial_tool,
            color_idx: 0,
            stroke_w: 4.0,
            annotations: Vec::new(),
            in_progress: None,
            dragging: false,
            start: None,
            current: None,
            hover_toolbar: None,
            toolbar_hits: Vec::new(),
            toolbar_rect: None,
            toolbar_pos: None,
            dragging_toolbar: false,
            toolbar_drag_offset: (0.0, 0.0),
            cached_size: (0, 0),
            cached_committed: None,
            cached_dim_select: None,
            cached_dim_ocr: None,
            committed_dirty: true,
            dim_dirty: true,
        }
    }

    pub fn begin_toolbar_drag(&mut self, px: f32, py: f32) {
        if let Some(r) = self.toolbar_rect {
            self.toolbar_pos = Some((r.x, r.y));
            self.toolbar_drag_offset = (px - r.x, py - r.y);
            self.dragging_toolbar = true;
            self.hover_toolbar = None;
        }
    }

    pub fn update_toolbar_drag(&mut self, px: f32, py: f32, screen_w: f32, screen_h: f32) {
        if !self.dragging_toolbar {
            return;
        }
        let (bw, bh) = self
            .toolbar_rect
            .map(|r| (r.w, r.h))
            .unwrap_or((460.0, 44.0));
        let pad = 8.0f32;
        let nx = (px - self.toolbar_drag_offset.0).clamp(pad, (screen_w - bw - pad).max(pad));
        let ny = (py - self.toolbar_drag_offset.1).clamp(pad, (screen_h - bh - pad).max(pad));
        self.toolbar_pos = Some((nx, ny));
    }

    pub fn finish_toolbar_drag(&mut self) {
        self.dragging_toolbar = false;
    }

    pub fn set_hover(&mut self, hit: Option<ToolbarHit>) -> bool {
        if self.hover_toolbar != hit {
            self.hover_toolbar = hit;
            true
        } else {
            false
        }
    }

    pub fn current_color(&self) -> Color {
        let (r, g, b) = PALETTE[self.color_idx.min(PALETTE.len() - 1)];
        Color::from_rgba8(r, g, b, 255)
    }

    pub fn hit_test_toolbar(&self, px: f32, py: f32) -> Option<ToolbarHit> {
        for (rect, hit) in self.toolbar_hits.iter().rev() {
            if rect.contains(px, py) {
                return Some(*hit);
            }
        }
        None
    }

    pub fn is_over_toolbar(&self, px: f32, py: f32) -> bool {
        self.toolbar_rect
            .map(|r| r.contains(px, py))
            .unwrap_or(false)
    }

    pub fn selection_rect_px(&self, max_w: u32, max_h: u32) -> Option<(i32, i32, u32, u32)> {
        let (x0, y0) = self.start?;
        let (x1, y1) = self.current?;
        let lx = x0.min(x1).round().clamp(0.0, max_w as f32) as i32;
        let ly = y0.min(y1).round().clamp(0.0, max_h as f32) as i32;
        let rx = x0.max(x1).round().clamp(0.0, max_w as f32) as i32;
        let ry = y0.max(y1).round().clamp(0.0, max_h as f32) as i32;
        if rx <= lx || ry <= ly {
            return None;
        }
        Some((lx, ly, (rx - lx) as u32, (ry - ly) as u32))
    }

    pub fn begin_draw(&mut self, px: f32, py: f32, ov_w: u32, ov_h: u32) {
        let (fx, fy) = self.to_frozen_coords(px, py, ov_w, ov_h);
        let color = self.current_color();
        let kind = match self.tool {
            ScreenshotTool::Pen => AnnotationKind::Stroke(vec![(fx, fy)]),
            ScreenshotTool::Highlighter => AnnotationKind::Highlight(vec![(fx, fy)]),
            ScreenshotTool::Arrow => AnnotationKind::Arrow {
                from: (fx, fy),
                to: (fx, fy),
            },
            ScreenshotTool::Rect => AnnotationKind::Rect {
                from: (fx, fy),
                to: (fx, fy),
            },
            ScreenshotTool::Select | ScreenshotTool::Ocr => return,
        };
        let stroke_w = if self.tool == ScreenshotTool::Highlighter {
            22.0
        } else {
            self.stroke_w
        };
        self.in_progress = Some(Annotation {
            kind,
            color,
            stroke_w,
        });
        self.dragging = true;
    }

    pub fn update_draw(&mut self, px: f32, py: f32, ov_w: u32, ov_h: u32) {
        let (fx, fy) = self.to_frozen_coords(px, py, ov_w, ov_h);
        if let Some(ann) = &mut self.in_progress {
            match &mut ann.kind {
                AnnotationKind::Stroke(pts) | AnnotationKind::Highlight(pts) => {
                    if pts
                        .last()
                        .map(|(lx, ly)| (fx - lx).hypot(fy - ly) >= 1.5)
                        .unwrap_or(true)
                    {
                        pts.push((fx, fy));
                    }
                }
                AnnotationKind::Arrow { to, .. } | AnnotationKind::Rect { to, .. } => {
                    *to = (fx, fy);
                }
            }
        }
    }

    pub fn finish_draw(&mut self) {
        self.dragging = false;
        if let Some(ann) = self.in_progress.take() {
            self.annotations.push(ann);
            self.committed_dirty = true;
            self.dim_dirty = true;
        }
    }

    pub fn undo(&mut self) {
        if self.annotations.pop().is_some() {
            self.committed_dirty = true;
            self.dim_dirty = true;
        }
    }

    pub fn clear_annotations(&mut self) {
        if !self.annotations.is_empty() || self.in_progress.is_some() {
            self.annotations.clear();
            self.in_progress = None;
            self.committed_dirty = true;
            self.dim_dirty = true;
        }
    }

    pub fn composite_annotated(&self) -> Pixmap {
        let mut out = self.frozen.clone();
        for ann in &self.annotations {
            draw_annotation(&mut out, ann);
        }
        if let Some(cur) = &self.in_progress {
            draw_annotation(&mut out, cur);
        }
        out
    }

    fn to_frozen_coords(&self, px: f32, py: f32, ov_w: u32, ov_h: u32) -> (f32, f32) {
        let sx = self.frozen.width() as f32 / ov_w.max(1) as f32;
        let sy = self.frozen.height() as f32 / ov_h.max(1) as f32;
        (px * sx, py * sy)
    }

    fn ensure_committed_cache(&mut self, w: u32, h: u32) {
        if !self.committed_dirty && self.cached_size == (w, h) && self.cached_committed.is_some() {
            return;
        }
        let Some(mut base) = Pixmap::new(w, h) else {
            return;
        };
        let sx = w as f32 / self.frozen.width().max(1) as f32;
        let sy = h as f32 / self.frozen.height().max(1) as f32;
        if self.frozen.width() == w && self.frozen.height() == h {
            base.data_mut().copy_from_slice(self.frozen.data());
        } else {
            base.draw_pixmap(
                0,
                0,
                self.frozen.as_ref(),
                &PixmapPaint::default(),
                Transform::from_scale(sx, sy),
                None,
            );
        }
        for ann in &self.annotations {
            let scaled = scale_annotation(ann, sx, sy);
            draw_annotation(&mut base, &scaled);
        }
        self.cached_size = (w, h);
        self.cached_committed = Some(base);
        self.cached_dim_select = None;
        self.cached_dim_ocr = None;
        self.committed_dirty = false;
        self.dim_dirty = false;
    }

    fn ensure_dim_cache(&mut self, ocr: bool) {
        let Some(committed) = self.cached_committed.as_ref() else {
            return;
        };
        let slot = if ocr {
            &mut self.cached_dim_ocr
        } else {
            &mut self.cached_dim_select
        };
        if !self.dim_dirty && slot.is_some() {
            return;
        }
        if self.dim_dirty {
            self.cached_dim_select = None;
            self.cached_dim_ocr = None;
            self.dim_dirty = false;
        }
        let (tr, tg, tb, ta) = if ocr {
            (8u32, 22u32, 22u32, 124u32)
        } else {
            (10u32, 12u32, 16u32, 120u32)
        };
        let mut dimmed = committed.clone();
        let inv_a = 255 - ta;
        let pr = tr * ta;
        let pg = tg * ta;
        let pb = tb * ta;
        for px in dimmed.data_mut().as_chunks_mut::<4>().0 {
            px[0] = ((px[0] as u32 * inv_a + pr + 127) / 255).min(255) as u8;
            px[1] = ((px[1] as u32 * inv_a + pg + 127) / 255).min(255) as u8;
            px[2] = ((px[2] as u32 * inv_a + pb + 127) / 255).min(255) as u8;
            px[3] = 255;
        }
        if ocr {
            self.cached_dim_ocr = Some(dimmed);
        } else {
            self.cached_dim_select = Some(dimmed);
        }
    }

    pub fn render(&mut self, pixmap: &mut Pixmap, scale: f32, text: &mut TextRenderer) {
        self.toolbar_hits.clear();
        let w = pixmap.width();
        let h = pixmap.height();
        let s = scale.max(1.0);

        self.ensure_committed_cache(w, h);
        match self.tool {
            ScreenshotTool::Select => {
                self.ensure_dim_cache(false);
                if let Some(dimmed) = &self.cached_dim_select {
                    pixmap.data_mut().copy_from_slice(dimmed.data());
                }
                if let (Some((sx, sy, sw, sh)), Some(bright)) =
                    (self.selection_rect_px(w, h), &self.cached_committed)
                {
                    if sw >= 2 && sh >= 2 {
                        copy_region_from_source(pixmap, bright, sx, sy, sw, sh);
                        draw_selection_frame(
                            pixmap,
                            w,
                            h,
                            sx,
                            sy,
                            sw,
                            sh,
                            s,
                            theme::accent(),
                            &format!("{sw} × {sh}"),
                            text,
                        );
                    }
                }
            }
            ScreenshotTool::Ocr => {
                self.ensure_dim_cache(true);
                if let Some(dimmed) = &self.cached_dim_ocr {
                    pixmap.data_mut().copy_from_slice(dimmed.data());
                }
                if let (Some((sx, sy, sw, sh)), Some(bright)) =
                    (self.selection_rect_px(w, h), &self.cached_committed)
                {
                    if sw >= 2 && sh >= 2 {
                        copy_region_from_source(pixmap, bright, sx, sy, sw, sh);
                        draw_selection_frame(
                            pixmap,
                            w,
                            h,
                            sx,
                            sy,
                            sw,
                            sh,
                            s,
                            Color::from_rgba8(56, 201, 168, 255),
                            &format!("OCR  {sw} × {sh}"),
                            text,
                        );
                    }
                }
            }
            ScreenshotTool::Pen
            | ScreenshotTool::Arrow
            | ScreenshotTool::Rect
            | ScreenshotTool::Highlighter => {
                if let Some(committed) = &self.cached_committed {
                    pixmap.data_mut().copy_from_slice(committed.data());
                }
                if let Some(cur) = &self.in_progress {
                    let sx = w as f32 / self.frozen.width().max(1) as f32;
                    let sy = h as f32 / self.frozen.height().max(1) as f32;
                    let scaled = scale_annotation(cur, sx, sy);
                    draw_annotation(pixmap, &scaled);
                }
                stroke_rounded_rect(
                    pixmap,
                    1.0,
                    1.0,
                    w as f32 - 2.0,
                    h as f32 - 2.0,
                    0.0,
                    2.0 * s,
                    Color::from_rgba8(91, 156, 246, 110),
                );
            }
        }

        self.render_toolbar(pixmap, w as f32, h as f32, s, text);
    }

    fn render_toolbar(
        &mut self,
        pixmap: &mut Pixmap,
        screen_w: f32,
        screen_h: f32,
        s: f32,
        text: &mut TextRenderer,
    ) {
        let bar_h = 44.0 * s;
        let btn_sz = 32.0 * s;
        let btn_gap = 4.0 * s;
        let grip_w = 18.0 * s;

        let tools: &[ScreenshotTool] = &[
            ScreenshotTool::Select,
            ScreenshotTool::Ocr,
            ScreenshotTool::Pen,
            ScreenshotTool::Arrow,
            ScreenshotTool::Rect,
            ScreenshotTool::Highlighter,
        ];

        let mut total_w = 8.0 * s * 2.0; // left + right pad
        total_w += grip_w + 4.0 * s;
        total_w += tools.len() as f32 * btn_sz + (tools.len() - 1) as f32 * btn_gap;
        total_w += 17.0 * s; // divider 1
        total_w += PALETTE.len() as f32 * 24.0 * s;
        total_w += 17.0 * s; // divider 2
        total_w += 2.0 * btn_sz + btn_gap;

        let default_px = ((screen_w - total_w) * 0.5).max(8.0 * s);
        let default_py = if screen_h >= 620.0 * s {
            46.0 * s
        } else {
            16.0 * s
        };
        let (px, py) = match self.toolbar_pos {
            Some((tx, ty)) => (
                tx.clamp(8.0 * s, (screen_w - total_w - 8.0 * s).max(8.0 * s)),
                ty.clamp(8.0 * s, (screen_h - bar_h - 8.0 * s).max(8.0 * s)),
            ),
            None => (default_px, default_py),
        };
        let bar_rect = RectF {
            x: px,
            y: py,
            w: total_w,
            h: bar_h,
        };
        self.toolbar_rect = Some(bar_rect);

        draw_shadow_rounded_rect(pixmap, px, py, total_w, bar_h, bar_h * 0.5, 4);
        fill_rounded_rect(
            pixmap,
            px,
            py,
            total_w,
            bar_h,
            bar_h * 0.5,
            Color::from_rgba8(24, 26, 34, 244),
        );
        stroke_rounded_rect(
            pixmap,
            px,
            py,
            total_w,
            bar_h,
            bar_h * 0.5,
            1.0 * s,
            theme::border(),
        );

        let mut cx = px + 8.0 * s;
        let cy = py + bar_h * 0.5;

        // 6-dot drag grip handle on left edge
        let grip_rect = RectF {
            x: cx,
            y: cy - btn_sz * 0.5,
            w: grip_w,
            h: btn_sz,
        };
        let grip_active =
            self.dragging_toolbar || self.hover_toolbar == Some(ToolbarHit::DragHandle);
        if grip_active {
            fill_rounded_rect(
                pixmap,
                grip_rect.x,
                grip_rect.y,
                grip_rect.w,
                grip_rect.h,
                grip_w * 0.5,
                Color::from_rgba8(255, 255, 255, 26),
            );
        }
        let dot_color = if grip_active {
            Color::WHITE
        } else {
            Color::from_rgba8(152, 160, 180, 195)
        };
        let mut dots_paint = Paint::default();
        dots_paint.set_color(dot_color);
        dots_paint.anti_alias = true;
        let gcx = grip_rect.x + grip_rect.w * 0.5;
        for ry in -1..=1 {
            for rx in [-0.5f32, 0.5f32] {
                let mut pb = PathBuilder::new();
                pb.push_circle(gcx + rx * 4.4 * s, cy + ry as f32 * 4.6 * s, 1.35 * s);
                if let Some(path) = pb.finish() {
                    pixmap.fill_path(
                        &path,
                        &dots_paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }
        self.toolbar_hits.push((grip_rect, ToolbarHit::DragHandle));
        cx += grip_w + 4.0 * s;

        // Left group: 6 icon-only tool buttons
        for &tool in tools {
            let hit = ToolbarHit::Tool(tool);
            let active = self.tool == tool;
            let hovered = self.hover_toolbar == Some(hit);
            let rect = RectF {
                x: cx,
                y: cy - btn_sz * 0.5,
                w: btn_sz,
                h: btn_sz,
            };
            let bg = if active {
                if tool == ScreenshotTool::Ocr {
                    Color::from_rgba8(40, 152, 128, 245)
                } else {
                    Color::from_rgba8(68, 122, 210, 245)
                }
            } else if hovered {
                Color::from_rgba8(255, 255, 255, 36)
            } else {
                Color::TRANSPARENT
            };
            if active || hovered {
                fill_rounded_rect(pixmap, rect.x, rect.y, rect.w, rect.h, btn_sz * 0.5, bg);
            }
            let fg = if active || hovered {
                Color::WHITE
            } else {
                Color::from_rgba8(218, 224, 238, 240)
            };
            let icx = rect.x + rect.w * 0.5;
            let icy = rect.y + rect.h * 0.5;
            match tool {
                ScreenshotTool::Select => draw_icon_select(pixmap, icx, icy, s, fg),
                ScreenshotTool::Ocr => draw_icon_ocr(pixmap, icx, icy, s, fg),
                ScreenshotTool::Pen => draw_icon_pen(pixmap, icx, icy, s, fg),
                ScreenshotTool::Arrow => draw_icon_arrow(pixmap, icx, icy, s, fg),
                ScreenshotTool::Rect => draw_icon_rect(pixmap, icx, icy, s, fg),
                ScreenshotTool::Highlighter => draw_icon_highlighter(pixmap, icx, icy, s, fg),
            }
            self.toolbar_hits.push((rect, hit));
            cx += btn_sz + btn_gap;
        }

        // Divider 1
        cx += 4.0 * s;
        fill_rect(
            pixmap,
            cx,
            cy - 11.0 * s,
            1.0 * s,
            22.0 * s,
            Color::from_rgba8(255, 255, 255, 42),
        );
        cx += 9.0 * s;

        // Middle group: 5 color swatches
        for (idx, &(r, g, b)) in PALETTE.iter().enumerate() {
            let hit = ToolbarHit::Color(idx);
            let hovered = self.hover_toolbar == Some(hit);
            let sw_r = if hovered { 8.5 * s } else { 7.6 * s };
            let scx = cx + 10.0 * s;
            let rect = RectF {
                x: scx - 11.0 * s,
                y: cy - 11.0 * s,
                w: 22.0 * s,
                h: 22.0 * s,
            };
            let mut pb = PathBuilder::new();
            pb.push_circle(scx, cy, sw_r);
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(r, g, b, 255));
                paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            if idx == self.color_idx {
                stroke_rounded_rect(
                    pixmap,
                    scx - 10.5 * s,
                    cy - 10.5 * s,
                    21.0 * s,
                    21.0 * s,
                    10.5 * s,
                    2.0 * s,
                    Color::WHITE,
                );
            } else if hovered {
                stroke_rounded_rect(
                    pixmap,
                    scx - 10.5 * s,
                    cy - 10.5 * s,
                    21.0 * s,
                    21.0 * s,
                    10.5 * s,
                    1.2 * s,
                    Color::from_rgba8(255, 255, 255, 140),
                );
            }
            self.toolbar_hits.push((rect, hit));
            cx += 24.0 * s;
        }

        // Divider 2
        cx += 5.0 * s;
        fill_rect(
            pixmap,
            cx,
            cy - 11.0 * s,
            1.0 * s,
            22.0 * s,
            Color::from_rgba8(255, 255, 255, 42),
        );
        cx += 9.0 * s;

        // Right group: Undo + Clear (icon-only, no Accept/Cancel buttons)
        for hit in [ToolbarHit::Undo, ToolbarHit::Clear] {
            let hovered = self.hover_toolbar == Some(hit);
            let rect = RectF {
                x: cx,
                y: cy - btn_sz * 0.5,
                w: btn_sz,
                h: btn_sz,
            };
            if hovered {
                fill_rounded_rect(
                    pixmap,
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    btn_sz * 0.5,
                    Color::from_rgba8(255, 255, 255, 36),
                );
            }
            let fg = if hovered {
                Color::WHITE
            } else {
                Color::from_rgba8(218, 224, 238, 240)
            };
            let icx = rect.x + rect.w * 0.5;
            let icy = rect.y + rect.h * 0.5;
            match hit {
                ToolbarHit::Undo => draw_icon_undo(pixmap, icx, icy, s, fg),
                ToolbarHit::Clear => draw_icon_clear(pixmap, icx, icy, s, fg),
                _ => {}
            }
            self.toolbar_hits.push((rect, hit));
            cx += btn_sz + btn_gap;
        }

        // Hover tooltip pill with pointer triangle (flips above toolbar near screen bottom)
        if let Some(hover_hit) = self.hover_toolbar.filter(|_| !self.dragging_toolbar) {
            if let Some((target_rect, _)) = self.toolbar_hits.iter().find(|(_, h)| *h == hover_hit)
            {
                let tip = hover_hit.tooltip();
                let fs = 11.5 * s;
                let pad_x = 11.0 * s;
                let tw = text.measure(tip, fs, false) + pad_x * 2.0;
                let th = 26.0 * s;
                let anchor_x = target_rect.x + target_rect.w * 0.5;
                let tx = (anchor_x - tw * 0.5)
                    .max(8.0 * s)
                    .min((screen_w - tw - 8.0 * s).max(8.0 * s));
                let flip_above = bar_rect.y + bar_rect.h + 44.0 * s > screen_h;
                let ty = if flip_above {
                    (bar_rect.y - th - 10.0 * s).max(8.0 * s)
                } else {
                    bar_rect.y + bar_rect.h + 10.0 * s
                };

                let tri_x = anchor_x.clamp(tx + 10.0 * s, tx + tw - 10.0 * s);
                let mut tri = PathBuilder::new();
                if flip_above {
                    tri.move_to(tri_x, ty + th + 5.5 * s);
                    tri.line_to(tri_x - 5.5 * s, ty + th - 0.5 * s);
                    tri.line_to(tri_x + 5.5 * s, ty + th - 0.5 * s);
                } else {
                    tri.move_to(tri_x, ty - 5.5 * s);
                    tri.line_to(tri_x - 5.5 * s, ty + 0.5 * s);
                    tri.line_to(tri_x + 5.5 * s, ty + 0.5 * s);
                }
                tri.close();

                draw_shadow_rounded_rect(pixmap, tx, ty, tw, th, 8.0 * s, 3);
                fill_rounded_rect(
                    pixmap,
                    tx,
                    ty,
                    tw,
                    th,
                    8.0 * s,
                    Color::from_rgba8(20, 22, 30, 246),
                );
                stroke_rounded_rect(pixmap, tx, ty, tw, th, 8.0 * s, 1.0 * s, theme::border());
                if let Some(p) = tri.finish() {
                    let mut paint = Paint::default();
                    paint.set_color(Color::from_rgba8(20, 22, 30, 246));
                    paint.anti_alias = true;
                    pixmap.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                }
                text.draw_centered(
                    pixmap,
                    tip,
                    tx + tw * 0.5,
                    ty + th * 0.5 + fs * 0.35,
                    fs,
                    theme::text(),
                    false,
                );
            }
        }
    }
}

fn make_stroke(width: f32) -> Stroke {
    Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

fn stroke_path_color(pixmap: &mut Pixmap, pb: PathBuilder, width: f32, color: Color) {
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        pixmap.stroke_path(
            &path,
            &paint,
            &make_stroke(width),
            Transform::identity(),
            None,
        );
    }
}

fn draw_icon_select(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32, color: Color) {
    let r = 7.0 * s;
    let c = 3.2 * s;
    let w = 1.7 * s;
    let mut pb = PathBuilder::new();
    // 4 corner brackets
    pb.move_to(cx - r, cy - r + c);
    pb.line_to(cx - r, cy - r);
    pb.line_to(cx - r + c, cy - r);
    pb.move_to(cx + r - c, cy - r);
    pb.line_to(cx + r, cy - r);
    pb.line_to(cx + r, cy - r + c);
    pb.move_to(cx - r, cy + r - c);
    pb.line_to(cx - r, cy + r);
    pb.line_to(cx - r + c, cy + r);
    pb.move_to(cx + r - c, cy + r);
    pb.line_to(cx + r, cy + r);
    pb.line_to(cx + r, cy + r - c);
    // Subtle center dashed cross marks
    pb.move_to(cx - 2.0 * s, cy);
    pb.line_to(cx + 2.0 * s, cy);
    pb.move_to(cx, cy - 2.0 * s);
    pb.line_to(cx, cy + 2.0 * s);
    stroke_path_color(pixmap, pb, w, color);
}

fn draw_icon_ocr(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32, color: Color) {
    let r = 7.5 * s;
    let c = 3.0 * s;
    let mut pb = PathBuilder::new();
    // Viewfinder corners
    pb.move_to(cx - r, cy - r + c);
    pb.line_to(cx - r, cy - r);
    pb.line_to(cx - r + c, cy - r);
    pb.move_to(cx + r - c, cy - r);
    pb.line_to(cx + r, cy - r);
    pb.line_to(cx + r, cy - r + c);
    pb.move_to(cx - r, cy + r - c);
    pb.line_to(cx - r, cy + r);
    pb.line_to(cx - r + c, cy + r);
    pb.move_to(cx + r - c, cy + r);
    pb.line_to(cx + r, cy + r);
    pb.line_to(cx + r, cy + r - c);
    stroke_path_color(pixmap, pb, 1.6 * s, color);

    // 3 text lines inside scanner
    let mut lines = PathBuilder::new();
    lines.move_to(cx - 4.2 * s, cy - 3.0 * s);
    lines.line_to(cx + 4.2 * s, cy - 3.0 * s);
    lines.move_to(cx - 4.2 * s, cy);
    lines.line_to(cx + 4.2 * s, cy);
    lines.move_to(cx - 4.2 * s, cy + 3.0 * s);
    lines.line_to(cx + 1.8 * s, cy + 3.0 * s);
    stroke_path_color(pixmap, lines, 1.5 * s, color);
}

fn draw_icon_pen(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32, color: Color) {
    let mut pb = PathBuilder::new();
    // Diagonal pencil body outline + tip
    pb.move_to(cx - 6.2 * s, cy + 6.2 * s);
    pb.line_to(cx - 4.8 * s, cy + 1.8 * s);
    pb.line_to(cx + 2.8 * s, cy - 5.8 * s);
    pb.line_to(cx + 5.8 * s, cy - 2.8 * s);
    pb.line_to(cx - 1.8 * s, cy + 4.8 * s);
    pb.close();
    stroke_path_color(pixmap, pb, 1.55 * s, color);

    let mut nib = PathBuilder::new();
    nib.move_to(cx + 1.2 * s, cy - 4.2 * s);
    nib.line_to(cx + 4.2 * s, cy - 1.2 * s);
    stroke_path_color(pixmap, nib, 1.3 * s, color);
}

fn draw_icon_arrow(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.8 * s, cy + 5.8 * s);
    pb.line_to(cx + 5.2 * s, cy - 5.2 * s);
    pb.move_to(cx - 0.5 * s, cy - 5.4 * s);
    pb.line_to(cx + 5.4 * s, cy - 5.4 * s);
    pb.line_to(cx + 5.4 * s, cy + 0.5 * s);
    stroke_path_color(pixmap, pb, 1.9 * s, color);
}

fn draw_icon_rect(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32, color: Color) {
    stroke_rounded_rect(
        pixmap,
        cx - 6.8 * s,
        cy - 5.4 * s,
        13.6 * s,
        10.8 * s,
        2.2 * s,
        1.7 * s,
        color,
    );
}

fn draw_icon_highlighter(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32, color: Color) {
    // Highlight stripe bar along the bottom
    let hl_col = Color::from_rgba8(
        (color.red() * 255.0) as u8,
        (color.green() * 255.0) as u8,
        (color.blue() * 255.0) as u8,
        125,
    );
    fill_rounded_rect(
        pixmap,
        cx - 6.8 * s,
        cy + 3.8 * s,
        13.6 * s,
        3.2 * s,
        1.2 * s,
        hl_col,
    );
    // Broad tilted chisel-tip marker body
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 4.2 * s, cy + 3.2 * s);
    pb.line_to(cx - 1.5 * s, cy + 3.2 * s);
    pb.line_to(cx + 5.8 * s, cy - 4.1 * s);
    pb.line_to(cx + 2.8 * s, cy - 7.1 * s);
    pb.line_to(cx - 4.5 * s, cy + 0.2 * s);
    pb.close();
    stroke_path_color(pixmap, pb, 1.5 * s, color);
}

fn draw_icon_undo(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.5 * s, cy - 2.0 * s);
    pb.line_to(cx + 1.5 * s, cy - 2.0 * s);
    pb.cubic_to(
        cx + 6.2 * s,
        cy - 2.0 * s,
        cx + 6.2 * s,
        cy + 5.2 * s,
        cx + 1.0 * s,
        cy + 5.2 * s,
    );
    pb.line_to(cx - 3.5 * s, cy + 5.2 * s);
    stroke_path_color(pixmap, pb, 1.75 * s, color);

    let mut head = PathBuilder::new();
    head.move_to(cx - 2.6 * s, cy - 5.2 * s);
    head.line_to(cx - 6.0 * s, cy - 2.0 * s);
    head.line_to(cx - 2.6 * s, cy + 1.2 * s);
    stroke_path_color(pixmap, head, 1.75 * s, color);
}

fn draw_icon_clear(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32, color: Color) {
    // Lid line + small handle
    let mut lid = PathBuilder::new();
    lid.move_to(cx - 6.0 * s, cy - 3.6 * s);
    lid.line_to(cx + 6.0 * s, cy - 3.6 * s);
    lid.move_to(cx - 2.2 * s, cy - 3.6 * s);
    lid.line_to(cx - 2.2 * s, cy - 5.8 * s);
    lid.line_to(cx + 2.2 * s, cy - 5.8 * s);
    lid.line_to(cx + 2.2 * s, cy - 3.6 * s);
    stroke_path_color(pixmap, lid, 1.55 * s, color);

    // Can body + 2 ribs
    let mut body = PathBuilder::new();
    body.move_to(cx - 4.6 * s, cy - 3.2 * s);
    body.line_to(cx - 3.8 * s, cy + 6.0 * s);
    body.line_to(cx + 3.8 * s, cy + 6.0 * s);
    body.line_to(cx + 4.6 * s, cy - 3.2 * s);
    body.move_to(cx - 1.5 * s, cy - 0.6 * s);
    body.line_to(cx - 1.2 * s, cy + 3.6 * s);
    body.move_to(cx + 1.5 * s, cy - 0.6 * s);
    body.line_to(cx + 1.2 * s, cy + 3.6 * s);
    stroke_path_color(pixmap, body, 1.45 * s, color);
}

fn scale_annotation(ann: &Annotation, sx: f32, sy: f32) -> Annotation {
    if (sx - 1.0).abs() < 1e-4 && (sy - 1.0).abs() < 1e-4 {
        return ann.clone();
    }
    let scale_w = (sx + sy) * 0.5;
    let kind = match &ann.kind {
        AnnotationKind::Stroke(pts) => {
            AnnotationKind::Stroke(pts.iter().map(|&(x, y)| (x * sx, y * sy)).collect())
        }
        AnnotationKind::Highlight(pts) => {
            AnnotationKind::Highlight(pts.iter().map(|&(x, y)| (x * sx, y * sy)).collect())
        }
        AnnotationKind::Arrow { from, to } => AnnotationKind::Arrow {
            from: (from.0 * sx, from.1 * sy),
            to: (to.0 * sx, to.1 * sy),
        },
        AnnotationKind::Rect { from, to } => AnnotationKind::Rect {
            from: (from.0 * sx, from.1 * sy),
            to: (to.0 * sx, to.1 * sy),
        },
    };
    Annotation {
        kind,
        color: ann.color,
        stroke_w: ann.stroke_w * scale_w,
    }
}

fn draw_annotation(pixmap: &mut Pixmap, ann: &Annotation) {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    match &ann.kind {
        AnnotationKind::Stroke(pts) => {
            if pts.len() < 2 {
                if let Some(&(x, y)) = pts.first() {
                    let mut pb = PathBuilder::new();
                    pb.push_circle(x, y, ann.stroke_w * 0.5);
                    if let Some(p) = pb.finish() {
                        paint.set_color(ann.color);
                        pixmap.fill_path(
                            &p,
                            &paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
                return;
            }
            let mut pb = PathBuilder::new();
            pb.move_to(pts[0].0, pts[0].1);
            for &(x, y) in &pts[1..] {
                pb.line_to(x, y);
            }
            if let Some(path) = pb.finish() {
                paint.set_color(ann.color);
                pixmap.stroke_path(
                    &path,
                    &paint,
                    &make_stroke(ann.stroke_w),
                    Transform::identity(),
                    None,
                );
            }
        }
        AnnotationKind::Highlight(pts) => {
            if pts.len() < 2 {
                return;
            }
            let mut pb = PathBuilder::new();
            pb.move_to(pts[0].0, pts[0].1);
            for &(x, y) in &pts[1..] {
                pb.line_to(x, y);
            }
            if let Some(path) = pb.finish() {
                paint.set_color(Color::from_rgba8(
                    (ann.color.red() * 255.0) as u8,
                    (ann.color.green() * 255.0) as u8,
                    (ann.color.blue() * 255.0) as u8,
                    92,
                ));
                pixmap.stroke_path(
                    &path,
                    &paint,
                    &make_stroke(ann.stroke_w),
                    Transform::identity(),
                    None,
                );
            }
        }
        AnnotationKind::Arrow { from, to } => {
            let dx = to.0 - from.0;
            let dy = to.1 - from.1;
            let len = dx.hypot(dy);
            if len < 2.0 {
                return;
            }
            let mut pb = PathBuilder::new();
            pb.move_to(from.0, from.1);
            pb.line_to(to.0, to.1);
            paint.set_color(ann.color);
            if let Some(line) = pb.finish() {
                let stroke = Stroke {
                    width: ann.stroke_w,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&line, &paint, &stroke, Transform::identity(), None);
            }
            let ux = dx / len;
            let uy = dy / len;
            let head_len = (ann.stroke_w * 4.2).min(len * 0.6).max(12.0);
            let head_w = head_len * 0.45;
            let bx = to.0 - ux * head_len;
            let by = to.1 - uy * head_len;
            let mut hp = PathBuilder::new();
            hp.move_to(to.0, to.1);
            hp.line_to(bx - uy * head_w, by + ux * head_w);
            hp.line_to(bx + uy * head_w, by - ux * head_w);
            hp.close();
            if let Some(head) = hp.finish() {
                pixmap.fill_path(
                    &head,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
        AnnotationKind::Rect { from, to } => {
            let x = from.0.min(to.0);
            let y = from.1.min(to.1);
            let w = (from.0 - to.0).abs();
            let h = (from.1 - to.1).abs();
            if w >= 2.0 && h >= 2.0 {
                stroke_rounded_rect(pixmap, x, y, w, h, 4.0, ann.stroke_w, ann.color);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_selection_frame(
    pixmap: &mut Pixmap,
    w: u32,
    h: u32,
    sx: i32,
    sy: i32,
    sw: u32,
    sh: u32,
    s: f32,
    accent: Color,
    badge_text: &str,
    text: &mut TextRenderer,
) {
    let fx = sx as f32;
    let fy = sy as f32;
    let fw = sw as f32;
    let fh = sh as f32;
    stroke_rounded_rect(
        pixmap,
        fx + 1.0,
        fy + 1.0,
        (fw - 2.0).max(1.0),
        (fh - 2.0).max(1.0),
        0.0,
        1.0 * s,
        Color::from_rgba8(255, 255, 255, 175),
    );
    stroke_rounded_rect(pixmap, fx, fy, fw, fh, 0.0, 2.0 * s, accent);
    draw_corner_brackets(
        pixmap,
        fx,
        fy,
        fw,
        fh,
        (14.0 * s).min(fw * 0.4).min(fh * 0.4),
        3.2 * s,
    );

    let fs = 12.0 * s;
    let badge_w = text.measure(badge_text, fs, true) + 20.0 * s;
    let badge_h = 26.0 * s;
    let bx = (fx + fw - badge_w)
        .max(8.0 * s)
        .min(w as f32 - badge_w - 8.0 * s);
    let by = if fy > badge_h + 104.0 * s {
        fy - badge_h - 8.0 * s
    } else if fy + fh + badge_h + 12.0 * s < h as f32 {
        fy + fh + 8.0 * s
    } else {
        (fy + 8.0 * s).max(100.0 * s)
    };
    draw_shadow_rounded_rect(pixmap, bx, by, badge_w, badge_h, badge_h * 0.5, 2);
    fill_rounded_rect(
        pixmap,
        bx,
        by,
        badge_w,
        badge_h,
        badge_h * 0.5,
        Color::from_rgba8(24, 25, 32, 238),
    );
    stroke_rounded_rect(
        pixmap,
        bx,
        by,
        badge_w,
        badge_h,
        badge_h * 0.5,
        1.0 * s,
        accent,
    );
    text.draw_centered(
        pixmap,
        badge_text,
        bx + badge_w * 0.5,
        by + badge_h * 0.5 + fs * 0.34,
        fs,
        theme::text(),
        true,
    );
}

fn copy_region_from_source(dst: &mut Pixmap, src: &Pixmap, sx: i32, sy: i32, sw: u32, sh: u32) {
    let dw = dst.width() as i32;
    let dh = dst.height() as i32;
    let fw = src.width() as i32;
    let fh = src.height() as i32;
    if dw == fw && dh == fh {
        let d_stride = dw as usize * 4;
        let row_bytes = sw as usize * 4;
        let src_data = src.data();
        let dst_data = dst.data_mut();
        for row in 0..sh as i32 {
            let y = sy + row;
            if y < 0 || y >= dh {
                continue;
            }
            let off = y as usize * d_stride + sx as usize * 4;
            dst_data[off..off + row_bytes].copy_from_slice(&src_data[off..off + row_bytes]);
        }
    } else if let Some(mut mask) = tiny_skia::Mask::new(dst.width(), dst.height()) {
        if let Some(rect) = tiny_skia::Rect::from_xywh(sx as f32, sy as f32, sw as f32, sh as f32) {
            mask.fill_path(
                &tiny_skia::PathBuilder::from_rect(rect),
                tiny_skia::FillRule::Winding,
                false,
                Transform::identity(),
            );
            let scale_x = dst.width() as f32 / src.width().max(1) as f32;
            let scale_y = dst.height() as f32 / src.height().max(1) as f32;
            dst.draw_pixmap(
                0,
                0,
                src.as_ref(),
                &PixmapPaint::default(),
                Transform::from_scale(scale_x, scale_y),
                Some(&mask),
            );
        }
    }
}

fn draw_corner_brackets(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    len: f32,
    thickness: f32,
) {
    let c = Color::WHITE;
    fill_rect(pixmap, x - 1.0, y - 1.0, len, thickness, c);
    fill_rect(pixmap, x - 1.0, y - 1.0, thickness, len, c);
    fill_rect(pixmap, x + w - len + 1.0, y - 1.0, len, thickness, c);
    fill_rect(pixmap, x + w - thickness + 1.0, y - 1.0, thickness, len, c);
    fill_rect(pixmap, x - 1.0, y + h - thickness + 1.0, len, thickness, c);
    fill_rect(pixmap, x - 1.0, y + h - len + 1.0, thickness, len, c);
    fill_rect(
        pixmap,
        x + w - len + 1.0,
        y + h - thickness + 1.0,
        len,
        thickness,
        c,
    );
    fill_rect(
        pixmap,
        x + w - thickness + 1.0,
        y + h - len + 1.0,
        thickness,
        len,
        c,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_annotated_draws_pen_arrow_and_rect() {
        let mut frozen = Pixmap::new(200, 200).unwrap();
        frozen.fill(Color::from_rgba8(20, 20, 20, 255));
        let mut ss = ScreenshotState::new(frozen, ScreenshotTool::Pen);
        ss.begin_draw(10.0, 10.0, 200, 200);
        ss.update_draw(100.0, 10.0, 200, 200);
        ss.finish_draw();
        let comp = ss.composite_annotated();
        let idx = (10 * 200 + 50) * 4;
        assert!(comp.data()[idx] > 200);
        ss.undo();
        assert!(ss.annotations.is_empty());
    }

    #[test]
    fn icon_toolbar_has_expected_hits_and_hover_tooltip() {
        let frozen = Pixmap::new(1280, 800).unwrap();
        let mut canvas = Pixmap::new(1280, 800).unwrap();
        let mut text = TextRenderer::new();
        let mut ss = ScreenshotState::new(frozen, ScreenshotTool::Select);
        ss.render(&mut canvas, 1.0, &mut text);
        // 1 drag handle + 6 tools + 5 colors + undo + clear = 14 controls (no accept/cancel)
        assert_eq!(ss.toolbar_hits.len(), 14);
        let ocr_rect = ss
            .toolbar_hits
            .iter()
            .find(|(_, h)| *h == ToolbarHit::Tool(ScreenshotTool::Ocr))
            .unwrap()
            .0;
        let hit = ss.hit_test_toolbar(ocr_rect.x + 5.0, ocr_rect.y + 5.0);
        assert_eq!(hit, Some(ToolbarHit::Tool(ScreenshotTool::Ocr)));
        assert!(ss.set_hover(hit));
        assert!(!ss.set_hover(hit));
        ss.render(&mut canvas, 1.0, &mut text);
        assert_eq!(
            ToolbarHit::Tool(ScreenshotTool::Ocr).tooltip(),
            "Распознать текст — OCR (T)"
        );
        // Dragging toolbar clamps inside viewport
        let bar = ss.toolbar_rect.unwrap();
        ss.begin_toolbar_drag(bar.x + 6.0, bar.y + 10.0);
        ss.update_toolbar_drag(2500.0, 2500.0, 1280.0, 800.0);
        ss.finish_toolbar_drag();
        let (tx, ty) = ss.toolbar_pos.unwrap();
        assert!(tx <= 1280.0 - bar.w - 8.0 + 0.1);
        assert!(ty <= 800.0 - bar.h - 8.0 + 0.1);
    }

    #[test]
    fn cached_select_keeps_selection_bright_and_outside_dimmed() {
        let mut frozen = Pixmap::new(320, 200).unwrap();
        frozen.fill(Color::from_rgba8(200, 200, 200, 255));
        let mut canvas = Pixmap::new(320, 200).unwrap();
        let mut text = TextRenderer::new();
        let mut ss = ScreenshotState::new(frozen, ScreenshotTool::Select);
        ss.start = Some((100.0, 80.0));
        ss.current = Some((200.0, 150.0));
        ss.render(&mut canvas, 1.0, &mut text);
        // Inside selection remains bright
        let inside = (120 * 320 + 150) * 4;
        assert!(canvas.data()[inside] >= 195);
        // Outside selection (and away from toolbar) is dimmed
        let outside = (180 * 320 + 20) * 4;
        assert!(canvas.data()[outside] < 140);
    }

    #[test]
    fn ultrawide_3440x1440_screenshot_render_timing() {
        let mut frozen = Pixmap::new(3440, 1440).unwrap();
        frozen.fill(Color::from_rgba8(120, 140, 180, 255));
        let mut canvas = Pixmap::new(3440, 1440).unwrap();
        let mut text = TextRenderer::new();
        let mut ss = ScreenshotState::new(frozen, ScreenshotTool::Select);
        // Warm cache
        ss.render(&mut canvas, 1.0, &mut text);
        let t0 = std::time::Instant::now();
        for i in 0..5 {
            let x = 200.0 + i as f32 * 40.0;
            ss.start = Some((100.0, 100.0));
            ss.current = Some((x + 600.0, 800.0));
            ss.render(&mut canvas, 1.0, &mut text);
        }
        let per_frame_ms = t0.elapsed().as_secs_f64() * 1000.0 / 5.0;
        eprintln!("3440x1440 screenshot render: {per_frame_ms:.2} ms/frame");
    }
}
