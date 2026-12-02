//! 파일 비교 분석기 UI
//!
//! - 좌/우 패널에 파일 드래그 앤 드롭
//! - CRC32 / MD5 / SHA-1 / SHA-256 / SHA-512 비교
//! - 텍스트는 라인 diff, 바이너리는 16바이트 hex diff
//! - 차이 영역은 형광색 배경으로 표시

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use chardetng::EncodingDetector;
use eframe::egui;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout, Pos2,
    Rect, RichText, Sense, Stroke, Ui, Vec2,
};
use encoding_rs::{EUC_KR, WINDOWS_1252};

use crate::diff::{self, ByteCompare, RowKind, TextCompare};
use crate::hashing::{self, Algo, Hashes};

const TEXT_LIMIT: u64 = 8 * 1024 * 1024; // 텍스트 diff 최대 크기
const PREVIEW_LIMIT: usize = 512 * 1024; // hex 미리보기 크기

const HIGHLIGHT_CHANGED: Color32 = Color32::from_rgb(0xEC, 0xFF, 0x3F); // 형광 노랑
const HIGHLIGHT_ADDED: Color32 = Color32::from_rgb(0x8B, 0xFF, 0x7A); // 형광 초록
const HIGHLIGHT_REMOVED: Color32 = Color32::from_rgb(0xFF, 0x8F, 0xCF); // 형광 핑크
const HIGHLIGHT_INK: Color32 = Color32::from_rgb(0x10, 0x12, 0x00);
const OK_COLOR: Color32 = Color32::from_rgb(0x46, 0xC8, 0x78);
const BAD_COLOR: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x6B);
const WARN_COLOR: Color32 = Color32::from_rgb(0xFF, 0xB2, 0x3F);

const APP_TITLE: &str = "파일 비교 분석기";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Left,
    Right,
}

impl Side {
    fn idx(self) -> u8 {
        match self {
            Side::Left => 0,
            Side::Right => 1,
        }
    }

    fn other(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Side::Left => "왼쪽",
            Side::Right => "오른쪽",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ViewMode {
    Text,
    Bytes,
}

struct LoadedFile {
    id: u64,
    path: PathBuf,
    name: String,
    size: u64,
    modified: Option<SystemTime>,
    text: Option<Arc<str>>,
    text_note: Option<String>,
    total_lines: usize,
    crlf: bool,
    ends_with_newline: bool,
    preview: Vec<u8>,
    hashes: Option<Hashes>,
    hash_error: Option<String>,
    hash_ms: Option<u128>,
    hashing: bool,
}

struct CompareState {
    key: (u64, u64),
    bytes: ByteCompare,
    text: Option<TextCompare>,
    text_pending: bool,
    text_error: Option<String>,
}

struct TextCompareEvent {
    key: (u64, u64),
    result: Result<TextCompare, String>,
}

enum CardAction {
    None,
    Clear,
    Browse,
}

pub struct CompareApp {
    dark: bool,
    ctx: egui::Context,
    left: Option<LoadedFile>,
    right: Option<LoadedFile>,
    left_error: Option<String>,
    right_error: Option<String>,

    hash_tx: Sender<hashing::HashEvent>,
    hash_rx: Receiver<hashing::HashEvent>,
    diff_tx: Sender<TextCompareEvent>,
    diff_rx: Receiver<TextCompareEvent>,
    seq: u64,

    compare: Option<CompareState>,
    pending_text_key: Option<(u64, u64)>,

    view: ViewMode,
    view_auto: bool,
    only_diffs: bool,
    text_visible: Vec<usize>,
    byte_visible: Vec<usize>,

    left_rect: Rect,
    right_rect: Rect,
    pointer: Option<Pos2>,
    drop_hover_side: Option<Side>,
}

impl CompareApp {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Vec<PathBuf>) -> Self {
        install_fonts(&cc.egui_ctx);

        cc.egui_ctx.all_styles_mut(|style| {
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(8.0, 3.0);
            // 기본 텍스트 스타일도 3px 키운다.
            for font_id in style.text_styles.values_mut() {
                font_id.size += 3.0;
            }
        });
        cc.egui_ctx.set_theme(egui::Theme::Dark);

        let (hash_tx, hash_rx) = channel();
        let (diff_tx, diff_rx) = channel();

        let mut app = Self {
            dark: true,
            ctx: cc.egui_ctx.clone(),
            left: None,
            right: None,
            left_error: None,
            right_error: None,
            hash_tx,
            hash_rx,
            diff_tx,
            diff_rx,
            seq: 0,
            compare: None,
            pending_text_key: None,
            view: ViewMode::Text,
            view_auto: true,
            only_diffs: false,
            text_visible: Vec::new(),
            byte_visible: Vec::new(),
            left_rect: Rect::NOTHING,
            right_rect: Rect::NOTHING,
            pointer: None,
            drop_hover_side: None,
        };

        if let Some(path) = args.first() {
            app.load_file(Side::Left, path.clone());
        }
        if let Some(path) = args.get(1) {
            app.load_file(Side::Right, path.clone());
        }

        app
    }

    // ---------------------------------------------------------------- 상태

    fn slot(&self, side: Side) -> Option<&LoadedFile> {
        match side {
            Side::Left => self.left.as_ref(),
            Side::Right => self.right.as_ref(),
        }
    }

    fn slot_mut(&mut self, side: Side) -> &mut Option<LoadedFile> {
        match side {
            Side::Left => &mut self.left,
            Side::Right => &mut self.right,
        }
    }

    fn error(&self, side: Side) -> Option<&str> {
        match side {
            Side::Left => self.left_error.as_deref(),
            Side::Right => self.right_error.as_deref(),
        }
    }

    fn error_mut(&mut self, side: Side) -> &mut Option<String> {
        match side {
            Side::Left => &mut self.left_error,
            Side::Right => &mut self.right_error,
        }
    }

    fn load_file(&mut self, side: Side, path: PathBuf) {
        self.seq += 1;
        let id = self.seq;
        self.compare = None;
        self.pending_text_key = None;
        self.text_visible.clear();
        self.byte_visible.clear();
        *self.error_mut(side) = None;
        *self.slot_mut(side) = None;

        match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => {
                let size = meta.len();
                let modified = meta.modified().ok();
                let name = path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());

                let preview = read_preview(&path);
                let (text, text_note) = read_text_limited(&path, size);
                let total_lines = text.as_deref().map(|t| t.lines().count()).unwrap_or(0);
                let crlf = text.as_deref().map(|t| t.contains("\r\n")).unwrap_or(false);
                let ends_with_newline = text.as_deref().map(|t| t.ends_with('\n')).unwrap_or(false);

                let file = LoadedFile {
                    id,
                    path: path.clone(),
                    name,
                    size,
                    modified,
                    text,
                    text_note,
                    total_lines,
                    crlf,
                    ends_with_newline,
                    preview,
                    hashes: None,
                    hash_error: None,
                    hash_ms: None,
                    hashing: true,
                };
                *self.slot_mut(side) = Some(file);
                let wake_ctx = self.ctx.clone();
                hashing::spawn_hash_job(path, id, side.idx(), self.hash_tx.clone(), move || {
                    wake_ctx.request_repaint()
                });
            }
            Ok(_) => {
                *self.error_mut(side) =
                    Some("폴더는 비교할 수 없습니다. 파일을 선택하세요.".into());
            }
            Err(e) => {
                *self.error_mut(side) = Some(format!("파일을 열 수 없습니다: {e}"));
            }
        }

        self.view_auto = true;
    }

    fn clear(&mut self, side: Side) {
        *self.slot_mut(side) = None;
        *self.error_mut(side) = None;
        self.compare = None;
        self.pending_text_key = None;
        self.text_visible.clear();
        self.byte_visible.clear();
    }

    fn clear_all(&mut self) {
        self.left = None;
        self.right = None;
        self.left_error = None;
        self.right_error = None;
        self.compare = None;
        self.pending_text_key = None;
        self.text_visible.clear();
        self.byte_visible.clear();
    }

    fn set_theme(&mut self, ctx: &egui::Context, dark: bool) {
        self.dark = dark;
        ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        ctx.request_repaint();
    }

    fn both_text(&self) -> bool {
        matches!(
            (&self.left, &self.right),
            (Some(l), Some(r)) if l.text.is_some() && r.text.is_some()
        )
    }

    fn effective_mode(&self) -> ViewMode {
        let mode = if self.view_auto {
            if self.both_text() {
                ViewMode::Text
            } else {
                ViewMode::Bytes
            }
        } else {
            self.view
        };
        if mode == ViewMode::Text && !self.both_text() {
            ViewMode::Bytes
        } else {
            mode
        }
    }

    fn rebuild_views(&mut self) {
        self.text_visible.clear();
        self.byte_visible.clear();
        if let Some(compare) = &self.compare {
            if let Some(text) = &compare.text {
                if self.only_diffs {
                    self.text_visible.extend(text.diff_rows.iter().copied());
                } else {
                    self.text_visible.extend(0..text.rows.len());
                }
            }
            if self.only_diffs {
                self.byte_visible
                    .extend(compare.bytes.diff_rows.iter().copied());
            } else {
                self.byte_visible.extend(0..compare.bytes.rows);
            }
        }
    }

    // ---------------------------------------------------------------- 작업

    fn poll_workers(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.hash_rx.try_recv() {
            let side = if event.side == 0 {
                Side::Left
            } else {
                Side::Right
            };
            let mut applied = false;
            if let Some(file) = self.slot_mut(side) {
                if file.id == event.seq {
                    file.hashing = false;
                    file.hash_ms = Some(event.elapsed_ms);
                    match event.result {
                        Ok(hashes) => file.hashes = Some(hashes),
                        Err(err) => file.hash_error = Some(err),
                    }
                    applied = true;
                }
            }
            if applied {
                ctx.request_repaint();
            }
        }

        while let Ok(event) = self.diff_rx.try_recv() {
            let mut rebuild = false;
            if let Some(compare) = self.compare.as_mut() {
                if compare.key == event.key {
                    compare.text_pending = false;
                    match event.result {
                        Ok(text) => {
                            compare.text = Some(text);
                            rebuild = true;
                        }
                        Err(err) => compare.text_error = Some(err),
                    }
                }
            }
            if rebuild {
                self.rebuild_views();
            }
            if self.pending_text_key == Some(event.key) {
                self.pending_text_key = None;
            }
            ctx.request_repaint();
        }

        if self.is_busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn is_busy(&self) -> bool {
        let hashing = self.left.as_ref().is_some_and(|f| f.hashing)
            || self.right.as_ref().is_some_and(|f| f.hashing);
        hashing || self.pending_text_key.is_some()
    }

    fn ensure_compare(&mut self, ctx: &egui::Context) {
        if self.left.is_none() || self.right.is_none() {
            self.compare = None;
            self.pending_text_key = None;
            return;
        }

        let left = self.left.as_ref().unwrap();
        let right = self.right.as_ref().unwrap();
        let key = (left.id, right.id);

        if self.compare.as_ref().map(|c| c.key) == Some(key) {
            return;
        }

        let bytes = diff::compare_bytes(&left.preview, &right.preview, left.size, right.size);
        let left_text = left.text.clone();
        let right_text = right.text.clone();
        let want_text = left_text.is_some() && right_text.is_some();

        self.compare = Some(CompareState {
            key,
            bytes,
            text: None,
            text_pending: want_text,
            text_error: None,
        });
        self.rebuild_views();

        if want_text && self.pending_text_key != Some(key) {
            self.pending_text_key = Some(key);
            let left_text = left_text.unwrap();
            let right_text = right_text.unwrap();
            let tx = self.diff_tx.clone();
            let wake_ctx = ctx.clone();
            std::thread::spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    diff::compare_text(&left_text, &right_text)
                }))
                .map_err(|_| "텍스트 비교 중 오류가 발생했습니다.".to_string());
                let _ = tx.send(TextCompareEvent { key, result });
                wake_ctx.request_repaint();
            });
            ctx.request_repaint();
        }
    }

    fn handle_input(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let (dropped, pointer, dragging) = ctx.input(|i| {
            (
                i.raw.dropped_files.clone(),
                i.pointer.hover_pos(),
                !i.raw.hovered_files.is_empty(),
            )
        });

        // OLE 드래그 중에는 egui가 마우스 좌표를 갱신하지 못하는 경우가 있어
        // OS 커서 위치를 직접 읽어 좌/우 패널을 판정한다.
        if dragging || !dropped.is_empty() {
            if let Some(pos) = os_cursor_in_window(ctx, frame) {
                self.pointer = Some(pos);
            }
        } else if let Some(pos) = pointer {
            self.pointer = Some(pos);
        }

        self.drop_hover_side = if dragging {
            self.pointer.and_then(|pos| self.side_at(pos))
        } else {
            None
        };

        if dragging {
            // 드래그 중에는 커서 위치를 주기적으로 다시 읽어 하이라이트를 갱신한다.
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        if dropped.is_empty() {
            return;
        }

        let paths: Vec<PathBuf> = dropped
            .iter()
            .filter_map(|file| file.path.clone())
            .collect();
        if paths.len() >= 2 {
            self.load_file(Side::Left, paths[0].clone());
            self.load_file(Side::Right, paths[1].clone());
        } else if let Some(path) = paths.first() {
            let side = self
                .pointer
                .and_then(|pos| self.side_at(pos))
                .unwrap_or_else(|| {
                    if self.left.is_none() {
                        Side::Left
                    } else if self.right.is_none() {
                        Side::Right
                    } else {
                        Side::Left
                    }
                });
            self.load_file(side, path.clone());
        }
        ctx.request_repaint();
    }

    fn side_at(&self, pos: Pos2) -> Option<Side> {
        if self.left_rect.contains(pos) {
            Some(Side::Left)
        } else if self.right_rect.contains(pos) {
            Some(Side::Right)
        } else {
            None
        }
    }

    // ---------------------------------------------------------------- UI

    fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .frame(
                Frame::none()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(egui::Margin::symmetric(16.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("🔬").size(23.0));
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(APP_TITLE).strong().size(20.0));
                            Frame::none()
                                .fill(ui.visuals().widgets.noninteractive.bg_fill)
                                .rounding(4.0)
                                .inner_margin(egui::Margin::symmetric(6.0, 1.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("v{APP_VERSION}")).size(12.0).weak(),
                                    );
                                });
                        });
                        ui.label(
                            RichText::new("두 파일을 좌우 창에 드래그 앤 드롭하세요")
                                .size(14.0)
                                .weak(),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let theme_label = if self.dark {
                            "☀ 라이트"
                        } else {
                            "🌙 다크"
                        };
                        if ui.button(theme_label).clicked() {
                            self.set_theme(ctx, !self.dark);
                        }
                        if ui.button("모두 지우기").clicked() {
                            self.clear_all();
                        }
                    });
                });
            });
    }

    fn cards(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("cards")
            .frame(
                Frame::none()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(egui::Margin::symmetric(16.0, 6.0)),
            )
            .show(ctx, |ui| {
                let available = ui.available_width();
                let gap = 12.0;
                let col_w = ((available - gap) / 2.0).max(120.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let left_rect = self.card(ui, Side::Left, col_w);
                    ui.add_space(gap);
                    let right_rect = self.card(ui, Side::Right, col_w);
                    self.left_rect = left_rect;
                    self.right_rect = right_rect;
                });
            });
    }

    fn card(&mut self, ui: &mut Ui, side: Side, width: f32) -> Rect {
        let visuals = ui.visuals().clone();
        let hovered = self.drop_hover_side == Some(side);
        let fill = if hovered {
            visuals.widgets.hovered.bg_fill
        } else if visuals.dark_mode {
            Color32::from_rgb(24, 26, 32)
        } else {
            Color32::from_rgb(247, 248, 251)
        };
        let stroke = if hovered {
            Stroke::new(2.0_f32, visuals.selection.bg_fill)
        } else {
            Stroke::new(1.0_f32, visuals.widgets.noninteractive.bg_stroke.color)
        };
        let margin = 14.0;
        let inner_w = (width - margin * 2.0).max(80.0);

        let mut action = CardAction::None;
        let resp = Frame::none()
            .fill(fill)
            .stroke(stroke)
            .rounding(10.0)
            .inner_margin(egui::Margin::same(margin))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    ui.set_min_height(240.0);
                    let file = self.slot(side);
                    let error = self.error(side);
                    let other = self.slot(side.other());
                    action = card_contents(ui, side, file, error, other);
                });
            })
            .response;

        match action {
            CardAction::None => {}
            CardAction::Clear => self.clear(side),
            CardAction::Browse => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("비교할 파일 선택")
                    .pick_file()
                {
                    self.load_file(side, path);
                }
            }
        }

        resp.rect
    }

    fn compare_panel(&mut self, ui: &mut Ui) {
        let mode_before = self.effective_mode();
        let both = self.left.is_some() && self.right.is_some();
        let text_available = self.both_text();

        let mut new_mode: Option<ViewMode> = None;
        let mut only = self.only_diffs;
        let mut toggle_only = false;

        ui.horizontal(|ui| {
            if text_available {
                if ui
                    .selectable_label(mode_before == ViewMode::Text, "📝 텍스트 비교")
                    .clicked()
                {
                    new_mode = Some(ViewMode::Text);
                }
            } else {
                Frame::none()
                    .rounding(3.0)
                    .inner_margin(egui::Margin::symmetric(8.0, 3.0))
                    .show(ui, |ui| {
                        ui.label(RichText::new("📝 텍스트 비교").size(17.0).weak())
                            .on_hover_text("두 파일 모두 UTF-8 텍스트일 때 사용할 수 있습니다");
                    });
            }
            if ui
                .selectable_label(mode_before == ViewMode::Bytes, "🔡 바이트 비교")
                .clicked()
            {
                new_mode = Some(ViewMode::Bytes);
            }

            if both {
                ui.separator();
                if ui.checkbox(&mut only, "차이만 보기").changed() {
                    toggle_only = true;
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(compare) = &self.compare {
                    if mode_before == ViewMode::Text {
                        if let Some(text) = &compare.text {
                            ui.label(
                                RichText::new(format!(
                                    "동일 {} · 변경 {} · 추가 {} · 삭제 {}",
                                    text.stats.equal,
                                    text.stats.changed,
                                    text.stats.added,
                                    text.stats.removed
                                ))
                                .size(13.0)
                                .weak(),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new(format!("미리보기 차이 {} B", compare.bytes.diff_bytes))
                                .size(13.0)
                                .weak(),
                        );
                    }
                }
            });
        });

        self.only_diffs = only;
        if let Some(mode) = new_mode {
            self.view = mode;
            self.view_auto = false;
        }
        if toggle_only {
            self.rebuild_views();
        }

        let mode = self.effective_mode();

        if mode == ViewMode::Text {
            if let (Some(left), Some(right)) = (&self.left, &self.right) {
                if let Some(warning) = newline_warning(left, right) {
                    ui.label(
                        RichText::new(format!("주의: {warning}"))
                            .size(13.5)
                            .color(WARN_COLOR),
                    );
                }
            }
        }

        ui.add_space(2.0);
        ui.separator();
        ui.add_space(4.0);

        let (left_missing, right_missing) = (self.left.is_none(), self.right.is_none());
        if left_missing && right_missing {
            empty_state(
                ui,
                "두 파일을 비교해 보세요",
                "왼쪽과 오른쪽 창에 각각 파일을 드래그하면 해시와 내용이 비교됩니다.",
            );
            return;
        }
        if left_missing || right_missing {
            empty_state(
                ui,
                "파일을 하나 더 추가하세요",
                "비어 있는 창에 비교할 파일을 드래그하거나 클릭해서 선택하세요.",
            );
            return;
        }

        let Some(compare) = self.compare.as_ref() else {
            centered_spinner(ui, "비교 준비 중…");
            return;
        };

        let mut switch_to_bytes = false;

        match mode {
            ViewMode::Text => match (&compare.text, compare.text_pending) {
                (Some(text), _) => {
                    if text.left_lines.is_empty() && text.right_lines.is_empty() {
                        empty_state(ui, "빈 파일", "두 텍스트 파일 모두 내용이 없습니다.");
                    } else if self.only_diffs && self.text_visible.is_empty() {
                        empty_state(ui, "차이가 없습니다", "두 텍스트 파일의 내용이 동일합니다.");
                    } else {
                        legend_text(ui);
                        if text.truncated {
                            ui.label(
                                RichText::new("60,000행까지만 표시합니다")
                                    .size(13.0)
                                    .color(WARN_COLOR),
                            );
                        }
                        render_text_diff(ui, text, &self.text_visible);
                    }
                }
                (None, true) => centered_spinner(ui, "텍스트 차이를 계산하는 중…"),
                (None, false) => {
                    let msg = compare
                        .text_error
                        .clone()
                        .unwrap_or_else(|| "텍스트 비교를 표시할 수 없습니다.".to_owned());
                    empty_state(ui, "텍스트 비교 불가", &msg);
                    if ui.button("바이트 비교로 보기").clicked() {
                        switch_to_bytes = true;
                    }
                }
            },
            ViewMode::Bytes => {
                if compare.bytes.rows == 0 {
                    empty_state(ui, "빈 파일", "두 파일 모두 0바이트입니다.");
                } else if self.only_diffs && self.byte_visible.is_empty() {
                    empty_state(
                        ui,
                        "미리보기 구간에 차이가 없습니다",
                        "전체 파일의 동일 여부는 위쪽 해시를 확인하세요.",
                    );
                } else {
                    binary_note(ui, self.left.as_ref(), self.right.as_ref());
                    byte_summary(ui, &compare.bytes);
                    render_byte_diff(ui, &compare.bytes, &self.byte_visible);
                }
            }
        }

        if switch_to_bytes {
            self.view = ViewMode::Bytes;
            self.view_auto = false;
        }
    }
}

impl eframe::App for CompareApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.handle_input(ctx, frame);
        self.poll_workers(ctx);
        self.ensure_compare(ctx);

        self.header(ctx);
        self.cards(ctx);
        egui::CentralPanel::default().show(ctx, |ui| {
            self.compare_panel(ui);
        });
    }
}

// -------------------------------------------------------------------- OS 커서

/// OLE 드래그 앤 드롭 중에도 실제 마우스 위치를 얻기 위해
/// Win32 `GetCursorPos` + `ScreenToClient`를 사용한다.
fn os_cursor_in_window(ctx: &egui::Context, frame: &eframe::Frame) -> Option<Pos2> {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }

        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetCursorPos(point: *mut Point) -> i32;
            fn ScreenToClient(hwnd: *mut core::ffi::c_void, point: *mut Point) -> i32;
        }

        let mut point = Point { x: 0, y: 0 };
        unsafe {
            if GetCursorPos(&mut point) == 0 {
                return None;
            }
        }

        let scale = ctx.pixels_per_point();

        if let Ok(handle) = frame.window_handle() {
            if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                unsafe {
                    if ScreenToClient(win32.hwnd.get() as *mut core::ffi::c_void, &mut point) != 0 {
                        return Some(Pos2::new(point.x as f32 / scale, point.y as f32 / scale));
                    }
                }
            }
        }

        // 창 핸들을 얻지 못한 경우 모니터 좌표 기반으로 보정한다.
        if let Some(client) = ctx.input(|i| i.viewport().inner_rect) {
            let screen = Pos2::new(point.x as f32 / scale, point.y as f32 / scale);
            return Some(Pos2::new(screen.x - client.min.x, screen.y - client.min.y));
        }

        None
    }

    #[cfg(not(windows))]
    {
        let _ = (ctx, frame);
        None
    }
}

// -------------------------------------------------------------------- 카드

fn card_contents(
    ui: &mut Ui,
    side: Side,
    file: Option<&LoadedFile>,
    error: Option<&str>,
    other: Option<&LoadedFile>,
) -> CardAction {
    let mut action = CardAction::None;

    ui.horizontal(|ui| {
        let icon = if file.is_some() { "📄" } else { "⬇" };
        ui.label(RichText::new(icon).size(20.0));

        let title = match file {
            Some(f) => f.name.clone(),
            None if error.is_some() => "불러오기 실패".to_owned(),
            None => format!("{} 파일", side.title()),
        };
        let title_tip = match file {
            Some(f) => f.path.display().to_string(),
            None => "여기로 파일을 끌어다 놓으세요".to_owned(),
        };
        let title_w = (ui.available_width() - 64.0).max(60.0);
        fixed_left(
            ui,
            Vec2::new(title_w, 26.0),
            egui::Label::new(RichText::new(title).strong().size(17.5)).truncate(),
        )
        .on_hover_text(title_tip);

        if file.is_some() {
            if ui
                .add(egui::Button::new(RichText::new("📂").size(15.0)).frame(false))
                .on_hover_text("다른 파일 선택")
                .clicked()
            {
                action = CardAction::Browse;
            }
            if ui
                .add(egui::Button::new(RichText::new("×").size(17.0)).frame(false))
                .on_hover_text("이 파일 비우기")
                .clicked()
            {
                action = CardAction::Clear;
            }
        }
    });

    match file {
        Some(f) => {
            ui.add(
                egui::Label::new(
                    RichText::new(f.path.display().to_string())
                        .size(13.0)
                        .weak(),
                )
                .truncate(),
            )
            .on_hover_text(f.path.display().to_string());

            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(fmt_size(f.size)).size(14.0));
                ui.label(RichText::new("·").size(14.0).weak());
                let modified = f
                    .modified
                    .map(fmt_time)
                    .unwrap_or_else(|| "수정 시각 없음".to_owned());
                ui.label(RichText::new(modified).size(14.0).weak());
                if f.text.is_some() {
                    ui.label(
                        RichText::new(format!("· {}줄", f.total_lines))
                            .size(14.0)
                            .weak(),
                    );
                }
                if f.hashes.is_some() {
                    if let Some(ms) = f.hash_ms {
                        ui.label(RichText::new(format!("· {ms}ms")).size(13.0).weak());
                    }
                }
            });

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            let other_hashes = other.and_then(|o| o.hashes.as_ref());
            for algo in Algo::ALL {
                let value = f.hashes.as_ref().map(|h| h.get(algo));
                let other_value = other_hashes.map(|h| h.get(algo));
                hash_row(ui, algo.label(), value, other_value, f.hashing);
            }

            if let Some(err) = &f.hash_error {
                ui.label(
                    RichText::new(format!("해시 오류: {err}"))
                        .size(13.0)
                        .color(BAD_COLOR),
                );
            }

            ui.add_space(2.0);

            let (verdict, color) = if other.is_none() {
                (
                    "상대 파일을 기다리는 중".to_owned(),
                    ui.visuals().weak_text_color(),
                )
            } else {
                match (f.hashes.as_ref(), other_hashes) {
                    (Some(a), Some(b)) => {
                        if f.size == other.map(|o| o.size).unwrap_or(u64::MAX)
                            && a.sha256 == b.sha256
                        {
                            ("두 파일 내용 동일".to_owned(), OK_COLOR)
                        } else {
                            let diff_count = Algo::ALL
                                .iter()
                                .filter(|algo| a.get(**algo) != b.get(**algo))
                                .count();
                            (
                                format!("≠ 내용 다름 ({diff_count}/5 해시 불일치)"),
                                BAD_COLOR,
                            )
                        }
                    }
                    (Some(_), None) => (
                        "상대 해시 계산 중…".to_owned(),
                        ui.visuals().weak_text_color(),
                    ),
                    _ => ("해시 계산 중…".to_owned(), ui.visuals().weak_text_color()),
                }
            };
            ui.label(RichText::new(verdict).size(14.0).strong().color(color));
        }
        None => {
            ui.add_space(4.0);
            if let Some(err) = error {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("오류: {err}"))
                            .size(14.0)
                            .color(BAD_COLOR),
                    )
                    .wrap(),
                );
            } else {
                ui.label(
                    RichText::new("파일을 여기에 드래그하거나 아래 버튼을 누르세요")
                        .size(14.0)
                        .weak(),
                );
            }

            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("⬇").size(29.0).weak());
                ui.add_space(6.0);
                if ui.button("📂 파일 선택").clicked() {
                    action = CardAction::Browse;
                }
                ui.add_space(8.0);
                let hint = if error.is_some() {
                    "다른 파일을 선택해 보세요"
                } else {
                    "CRC32 · MD5 · SHA-1/256/512 자동 계산"
                };
                ui.label(RichText::new(hint).size(12.5).weak());
            });
        }
    }

    action
}

fn hash_row(
    ui: &mut Ui,
    label: &str,
    value: Option<&str>,
    other_value: Option<&str>,
    hashing: bool,
) {
    ui.horizontal(|ui| {
        fixed_left(
            ui,
            Vec2::new(64.0, 23.0),
            egui::Label::new(RichText::new(label).size(12.5).weak()),
        );

        let (display, color) = match value {
            Some(v) => (v, ui.visuals().text_color()),
            None if hashing => ("계산 중…", ui.visuals().weak_text_color()),
            None => ("—", ui.visuals().weak_text_color()),
        };
        let value_w = (ui.available_width() - 32.0).max(20.0);
        let resp = fixed_left(
            ui,
            Vec2::new(value_w, 23.0),
            egui::Label::new(RichText::new(display).monospace().size(12.5).color(color))
                .truncate()
                .sense(Sense::click()),
        );

        if let Some(v) = value {
            resp.clone().on_hover_text(format!("{v}\n\n클릭하여 복사"));
            if resp.clicked() {
                ui.output_mut(|out| out.copied_text = v.to_owned());
            }
        }

        match (value, other_value) {
            (Some(a), Some(b)) => {
                let same = a == b;
                let (icon, color) = if same {
                    ("=", OK_COLOR)
                } else {
                    ("≠", BAD_COLOR)
                };
                ui.label(RichText::new(icon).size(15.0).strong().color(color))
                    .on_hover_text(if same { "일치" } else { "불일치" });
            }
            _ => {
                ui.label(RichText::new("·").size(13.0).weak());
            }
        }
    });
}

// -------------------------------------------------------------------- 비교 뷰

fn render_text_diff(ui: &mut Ui, model: &TextCompare, visible: &[usize]) {
    let row_h = 24.0;
    let font = FontId::monospace(14.5);
    let num_font = FontId::monospace(12.5);

    let text_color = ui.visuals().text_color();
    let weak = ui.visuals().weak_text_color();
    let separator_color = ui.visuals().widgets.noninteractive.bg_stroke.color;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, row_h, visible.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;

            let width = ui.available_width();
            let max_line = model.left_lines.len().max(model.right_lines.len()).max(1);
            let digits = max_line.to_string().len().max(2);
            let num_w = (digits as f32 * 8.0 + 12.0).min(78.0);
            let gap = 10.0;
            let text_w = ((width - num_w * 2.0 - gap * 3.0 - 8.0) / 2.0).max(40.0);
            let sep_x = num_w + gap + text_w + gap * 0.5;

            for visible_index in range {
                let row_index = visible[visible_index];
                let Some(row) = model.rows.get(row_index) else {
                    continue;
                };

                let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::hover());

                let left_text_rect = Rect::from_min_size(
                    Pos2::new(rect.left() + num_w + gap, rect.top()),
                    Vec2::new(text_w, row_h),
                );
                let right_text_rect = Rect::from_min_size(
                    Pos2::new(rect.left() + sep_x + gap * 0.5 + num_w + gap, rect.top()),
                    Vec2::new(text_w, row_h),
                );

                let highlight = match row.kind {
                    RowKind::Equal => None,
                    RowKind::Changed => Some(HIGHLIGHT_CHANGED),
                    RowKind::Removed => Some(HIGHLIGHT_REMOVED),
                    RowKind::Added => Some(HIGHLIGHT_ADDED),
                };

                if let Some(color) = highlight {
                    if row.left.is_some() {
                        ui.painter().rect_filled(left_text_rect, 2.0, color);
                    }
                    if row.right.is_some() {
                        ui.painter().rect_filled(right_text_rect, 2.0, color);
                    }
                }

                let left_number = row.left.map(|n| (n + 1).to_string()).unwrap_or_default();
                let right_number = row.right.map(|n| (n + 1).to_string()).unwrap_or_default();

                ui.painter().text(
                    Pos2::new(rect.left() + num_w - 4.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    left_number,
                    num_font.clone(),
                    weak,
                );
                ui.painter().text(
                    Pos2::new(
                        rect.left() + sep_x + gap * 0.5 + num_w - 4.0,
                        rect.center().y,
                    ),
                    Align2::RIGHT_CENTER,
                    right_number,
                    num_font.clone(),
                    weak,
                );
                ui.painter().vline(
                    rect.left() + sep_x,
                    rect.top()..=rect.bottom(),
                    Stroke::new(1.0_f32, separator_color),
                );

                let ink = if highlight.is_some() {
                    HIGHLIGHT_INK
                } else {
                    text_color
                };

                let left_line = row
                    .left
                    .and_then(|i| model.left_lines.get(i))
                    .map(String::as_str)
                    .unwrap_or("");
                let right_line = row
                    .right
                    .and_then(|i| model.right_lines.get(i))
                    .map(String::as_str)
                    .unwrap_or("");

                if !left_line.is_empty() {
                    ui.painter().with_clip_rect(left_text_rect).text(
                        Pos2::new(left_text_rect.left() + 2.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        left_line,
                        font.clone(),
                        ink,
                    );
                }
                if !right_line.is_empty() {
                    ui.painter().with_clip_rect(right_text_rect).text(
                        Pos2::new(right_text_rect.left() + 2.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        right_line,
                        font.clone(),
                        ink,
                    );
                }

                if row.kind != RowKind::Equal {
                    resp.on_hover_ui(|ui| {
                        ui.set_max_width(760.0);
                        if let Some(i) = row.left {
                            ui.label(
                                RichText::new(format!(
                                    "L{}  {}",
                                    i + 1,
                                    model.left_lines.get(i).map(String::as_str).unwrap_or("")
                                ))
                                .monospace()
                                .size(14.0),
                            );
                        }
                        if let Some(i) = row.right {
                            ui.label(
                                RichText::new(format!(
                                    "R{}  {}",
                                    i + 1,
                                    model.right_lines.get(i).map(String::as_str).unwrap_or("")
                                ))
                                .monospace()
                                .size(14.0),
                            );
                        }
                    });
                }
            }
        });
}

fn render_byte_diff(ui: &mut Ui, model: &ByteCompare, visible: &[usize]) {
    let row_h = 23.0;
    let mono = FontId::monospace(14.0);
    let text_color = ui.visuals().text_color();
    let weak = ui.visuals().weak_text_color();

    ui.label(
        RichText::new(format!("{:8}  {:<48} {}", "offset", "LEFT", "RIGHT"))
            .monospace()
            .size(14.0)
            .weak(),
    );

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, row_h, visible.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = ui.available_width();

            for visible_index in range {
                let row = visible[visible_index];
                let offset = row * diff::HEX_BYTES_PER_ROW;

                let mut job = LayoutJob::default();
                job.append(
                    &format!("{offset:08X}  "),
                    0.0,
                    text_format(&mono, weak, None),
                );

                for i in 0..diff::HEX_BYTES_PER_ROW {
                    let position = offset + i;
                    let differs = model.left.get(position) != model.right.get(position);
                    match model.left.get(position) {
                        Some(byte) => {
                            job.append(
                                &format!("{byte:02X} "),
                                0.0,
                                text_format(
                                    &mono,
                                    if differs { HIGHLIGHT_INK } else { text_color },
                                    differs.then_some(HIGHLIGHT_CHANGED),
                                ),
                            );
                        }
                        None => job.append("   ", 0.0, text_format(&mono, weak, None)),
                    }
                }

                job.append(" ", 0.0, text_format(&mono, weak, None));

                for i in 0..diff::HEX_BYTES_PER_ROW {
                    let position = offset + i;
                    let differs = model.left.get(position) != model.right.get(position);
                    match model.right.get(position) {
                        Some(byte) => {
                            job.append(
                                &format!("{byte:02X} "),
                                0.0,
                                text_format(
                                    &mono,
                                    if differs { HIGHLIGHT_INK } else { text_color },
                                    differs.then_some(HIGHLIGHT_CHANGED),
                                ),
                            );
                        }
                        None => job.append("   ", 0.0, text_format(&mono, weak, None)),
                    }
                }

                let galley = ui.painter().layout_job(job);
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::hover());
                ui.painter().with_clip_rect(rect).galley(
                    Pos2::new(rect.left(), rect.top() + 3.0),
                    galley,
                    text_color,
                );
            }
        });
}

fn text_format(font: &FontId, color: Color32, background: Option<Color32>) -> TextFormat {
    TextFormat {
        font_id: font.clone(),
        color,
        background: background.unwrap_or(Color32::TRANSPARENT),
        ..Default::default()
    }
}

// -------------------------------------------------------------------- 작은 UI 조각

fn fixed_left(ui: &mut Ui, size: Vec2, widget: impl egui::Widget) -> egui::Response {
    let rect = Rect::from_min_size(ui.cursor().min, size);
    let inner = ui.allocate_new_ui(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| ui.add(widget),
    );
    let used = inner.response.rect.width().min(size.x);
    if size.x > used {
        ui.add_space(size.x - used);
    }
    inner.inner
}

fn legend_text(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("형광색 = 내용 차이").size(12.5).weak());
        chip(ui, HIGHLIGHT_CHANGED, "변경");
        chip(ui, HIGHLIGHT_ADDED, "추가");
        chip(ui, HIGHLIGHT_REMOVED, "삭제");
    });
}

fn binary_note(ui: &mut Ui, left: Option<&LoadedFile>, right: Option<&LoadedFile>) {
    let mut notes = Vec::new();
    if let Some(file) = left {
        if file.text.is_none() {
            if let Some(note) = &file.text_note {
                notes.push(format!("왼쪽: {note}"));
            }
        }
    }
    if let Some(file) = right {
        if file.text.is_none() {
            if let Some(note) = &file.text_note {
                notes.push(format!("오른쪽: {note}"));
            }
        }
    }
    if !notes.is_empty() {
        ui.label(RichText::new(notes.join("  ·  ")).size(12.5).weak());
    }
}

fn byte_summary(ui: &mut Ui, model: &ByteCompare) {
    ui.horizontal(|ui| {
        chip(ui, HIGHLIGHT_CHANGED, "다른 바이트");
        let mut parts = vec![format!(
            "앞 {} 미리보기",
            fmt_size(model.preview_len as u64)
        )];
        if model.truncated {
            parts.push("이후 구간은 해시로 비교".to_owned());
        }
        if let Some(offset) = model.first_diff {
            parts.push(format!("첫 차이 0x{offset:08X} ({offset})"));
        } else if model.preview_len > 0 {
            parts.push("미리보기 구간 동일".to_owned());
        }
        ui.label(RichText::new(parts.join(" · ")).size(12.5).weak());
    });
}

fn chip(ui: &mut Ui, color: Color32, label: &str) {
    Frame::none()
        .fill(color)
        .rounding(3.0)
        .inner_margin(egui::Margin::symmetric(5.0, 1.0))
        .show(ui, |ui| {
            ui.label(RichText::new(label).size(12.0).color(HIGHLIGHT_INK));
        });
}

fn empty_state(ui: &mut Ui, title: &str, subtitle: &str) {
    let height = ui.available_height().max(120.0);
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), height),
        Layout::top_down(Align::Center),
        |ui| {
            ui.add_space((height * 0.27).min(180.0).max(18.0));
            ui.label(RichText::new("🔍").size(35.0).weak());
            ui.add_space(6.0);
            ui.label(RichText::new(title).size(17.0));
            ui.add_space(2.0);
            ui.label(RichText::new(subtitle).size(14.0).weak());
        },
    );
}

fn centered_spinner(ui: &mut Ui, text: &str) {
    let height = ui.available_height().max(100.0);
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), height),
        Layout::top_down(Align::Center),
        |ui| {
            ui.add_space((height * 0.35).min(200.0).max(20.0));
            ui.spinner();
            ui.add_space(4.0);
            ui.label(RichText::new(text).size(14.0).weak());
        },
    );
}

fn newline_warning(left: &LoadedFile, right: &LoadedFile) -> Option<String> {
    if left.text.is_none() || right.text.is_none() {
        return None;
    }
    let mut parts = Vec::new();
    if left.crlf != right.crlf {
        parts.push(format!(
            "줄바꿈 {} vs {}",
            if left.crlf { "CRLF" } else { "LF" },
            if right.crlf { "CRLF" } else { "LF" }
        ));
    }
    if left.ends_with_newline != right.ends_with_newline {
        parts.push("파일 끝 개행 유무 차이".to_owned());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

// -------------------------------------------------------------------- 파일 읽기

fn read_preview(path: &Path) -> Vec<u8> {
    use std::io::Read;

    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return Vec::new(),
    };
    let mut preview = Vec::with_capacity(PREVIEW_LIMIT.min(64 * 1024));
    let mut limited = file.take(PREVIEW_LIMIT as u64);
    if limited.read_to_end(&mut preview).is_err() {
        return Vec::new();
    }
    preview
}

fn read_text_limited(path: &Path, size: u64) -> (Option<Arc<str>>, Option<String>) {
    if size > TEXT_LIMIT {
        return (
            None,
            Some(format!(
                "텍스트 비교 한도({} MB)를 넘어 바이트 비교로 표시합니다.",
                TEXT_LIMIT / 1024 / 1024
            )),
        );
    }

    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) => return (None, Some(format!("파일을 읽을 수 없습니다: {err}"))),
    };

    let is_subtitle = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "smi" | "srt" | "ass" | "ssa" | "vtt" | "sub"
            )
        });

    match decode_text(&bytes, is_subtitle) {
        Ok(text) => (Some(Arc::from(text)), None),
        Err(note) => (None, Some(note)),
    }
}

/// 텍스트 디코딩.
///
/// SMI/SRT 자막 파일은 CP949(EUC-KR), Windows-1252, UTF-16으로 저장된 경우가 많아
/// UTF-8이 아니어도 해당 인코딩을 추가로 시도한다.
fn decode_text(bytes: &[u8], allow_legacy: bool) -> Result<String, String> {
    if bytes.is_empty() {
        return Ok(String::new());
    }

    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(rest)
            .map(str::to_owned)
            .map_err(|_| "UTF-8 텍스트가 아닙니다.".to_owned());
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, false);
    }

    let has_nul = bytes.iter().take(8192).any(|&byte| byte == 0);

    if !has_nul {
        if let Ok(text) = std::str::from_utf8(bytes) {
            return Ok(text.to_owned());
        }
    }

    if !allow_legacy {
        return Err(if has_nul {
            "바이너리 데이터(NUL 포함)".to_owned()
        } else {
            "UTF-8 텍스트가 아니어서 바이트 비교로 표시합니다.".to_owned()
        });
    }

    if has_nul {
        // BOM 없는 UTF-16 추정.
        // SMI는 ASCII 태그가 많아 NUL 바이트 위치로 엔디언을 판별할 수 있다.
        let sample_len = bytes.len().min(4096) & !1;
        if sample_len > 0 {
            let even_nuls = bytes[..sample_len]
                .iter()
                .step_by(2)
                .filter(|&&byte| byte == 0)
                .count();
            let odd_nuls = bytes[..sample_len]
                .iter()
                .skip(1)
                .step_by(2)
                .filter(|&&byte| byte == 0)
                .count();
            if odd_nuls > even_nuls {
                if let Ok(text) = decode_utf16(bytes, true) {
                    if looks_like_text(&text) {
                        return Ok(text);
                    }
                }
            } else if even_nuls > odd_nuls {
                if let Ok(text) = decode_utf16(bytes, false) {
                    if looks_like_text(&text) {
                        return Ok(text);
                    }
                }
            }
        }
    }

    // 자막 파일의 레거시 인코딩 자동 감지
    // - 한국 SMI/SRT: CP949(EUC-KR)
    // - 영문 SRT의 스마트 따옴표 등: Windows-1252
    let high_bytes = bytes.iter().filter(|&&byte| byte >= 0x80).count();
    let high_ratio = high_bytes as f32 / bytes.len() as f32;

    let mut detector = EncodingDetector::new();
    detector.feed(bytes, true);
    let guessed = detector.guess(None, false);

    let euc_text = decode_clean(EUC_KR, bytes);
    let win_text = decode_clean(WINDOWS_1252, bytes);

    let chosen = if guessed == EUC_KR {
        euc_text.or(win_text)
    } else if high_ratio >= 0.02 {
        // 비ASCII 바이트가 많으면 한글 자막일 가능성이 높다.
        // CP949와 Windows-1252를 모두 시도해 한글 음절이 많은 쪽을 고른다.
        match (euc_text, win_text) {
            (Some(euc), Some(win)) => {
                if count_hangul(&euc) > count_hangul(&win) {
                    Some(euc)
                } else {
                    Some(win)
                }
            }
            (euc, win) => euc.or(win),
        }
    } else {
        // 거의 ASCII인 영문 자막은 Windows-1252가 안전하다.
        win_text.or(euc_text)
    };

    if let Some(text) = chosen {
        return Ok(text);
    }

    Err("자막 파일을 UTF-8/CP949/Windows-1252/UTF-16으로 해석할 수 없습니다.".to_owned())
}

fn decode_clean(encoding: &'static encoding_rs::Encoding, bytes: &[u8]) -> Option<String> {
    let (decoded, had_errors) = encoding.decode_without_bom_handling(bytes);
    if !had_errors && looks_like_text(&decoded) {
        Some(decoded.into_owned())
    } else {
        None
    }
}

fn count_hangul(text: &str) -> usize {
    text.chars()
        .filter(|ch| ('\u{AC00}'..='\u{D7A3}').contains(ch))
        .count()
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Result<String, String> {
    if bytes.len() % 2 != 0 {
        return Err("UTF-16 데이터 길이가 올바르지 않습니다.".to_owned());
    }
    let units: Vec<u16> = if little_endian {
        bytes
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect()
    } else {
        bytes
            .chunks_exact(2)
            .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
            .collect()
    };
    let text =
        String::from_utf16(&units).map_err(|_| "UTF-16 텍스트를 해석할 수 없습니다.".to_owned())?;
    if text.contains('\0') {
        return Err("UTF-16 텍스트에 NUL 문자가 있습니다.".to_owned());
    }
    Ok(text)
}

fn looks_like_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let mut total = 0usize;
    let mut controls = 0usize;
    for ch in text.chars().take(8192) {
        total += 1;
        if ch == '\0' {
            return false;
        }
        if ch.is_control() && !matches!(ch, '\n' | '\r' | '\t') {
            controls += 1;
        }
    }
    controls * 20 <= total
}

// -------------------------------------------------------------------- 포맷/폰트

fn fmt_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

fn fmt_time(time: SystemTime) -> String {
    let datetime: chrono::DateTime<chrono::Local> = time.into();
    datetime.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 한글 폰트 우선순위 (시스템에 설치된 폰트만 사용, 실행 파일에 포함하지 않음)
///
/// 1. 나눔고딕코딩
/// 2. 나눔고딕
/// 3. 맑은 고딕
fn install_fonts(ctx: &egui::Context) {
    let Some((name, path)) = find_system_font() else {
        return;
    };
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };

    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert(name.clone(), FontData::from_owned(bytes));

    // 기본 라틴 폰트는 유지하고, 한글 글리프만 우선순위 폰트로 대체한다.
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        if let Some(list) = fonts.families.get_mut(&family) {
            list.push(name.clone());
        }
    }

    ctx.set_fonts(fonts);
}

fn find_system_font() -> Option<(String, PathBuf)> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(windir) = std::env::var_os("WINDIR") {
        dirs.push(PathBuf::from(windir).join("Fonts"));
    } else {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
    }

    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
                continue;
            };
            let ext = ext.to_ascii_lowercase();
            if ext != "ttf" && ext != "otf" {
                continue;
            }
            let Some(file_name) = path.file_name() else {
                continue;
            };
            let file_name = file_name.to_string_lossy().to_ascii_lowercase();
            // 굵은 폰트는 기본 본문용으로 적합하지 않으므로 건너뛴다.
            if file_name.contains("bold") {
                continue;
            }
            files.push((file_name, path));
        }
    }

    let pick = |needle: &str, exclude: Option<&str>| -> Option<PathBuf> {
        let mut matches: Vec<&(String, PathBuf)> = files
            .iter()
            .filter(|(file_name, _)| {
                file_name.contains(needle) && exclude.map_or(true, |ex| !file_name.contains(ex))
            })
            .collect();
        matches.sort_by(|a, b| a.0.cmp(&b.0));
        matches.first().map(|entry| entry.1.clone())
    };

    if let Some(path) = pick("nanumgothiccoding", None) {
        return Some(("NanumGothicCoding".to_owned(), path));
    }
    if let Some(path) = pick("nanumgothic", Some("coding")) {
        return Some(("NanumGothic".to_owned(), path));
    }
    if let Some((_, path)) = files
        .iter()
        .find(|(file_name, _)| file_name == "malgun.ttf")
    {
        return Some(("MalgunGothic".to_owned(), path.clone()));
    }
    if let Some(path) = pick("malgun", Some("sl")) {
        return Some(("MalgunGothic".to_owned(), path));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::decode_text;

    #[test]
    fn decodes_cp949_smi() {
        // '한글' (CP949/EUC-KR)
        let text = decode_text(&[0xC7, 0xD1, 0xB1, 0xDB], true).unwrap();
        assert_eq!(text, "한글");
    }

    #[test]
    fn decodes_utf16le_bom_smi() {
        // BOM + '한글' (UTF-16LE)
        let bytes = [0xFF, 0xFE, 0x5C, 0xD5, 0x00, 0xAE];
        assert_eq!(decode_text(&bytes, true).unwrap(), "한글");
    }

    #[test]
    fn decodes_utf8_smi() {
        let text = decode_text("<SYNC Start=1000><P Class=KRCC>안녕".as_bytes(), true).unwrap();
        assert!(text.contains("안녕"));
    }

    #[test]
    fn binary_is_not_text() {
        assert!(decode_text(&[0x00, 0x01, 0x02, 0x03], false).is_err());
    }

    #[test]
    fn decodes_windows1252_srt() {
        // 실제 영문 SRT처럼 대부분 ASCII이고 스마트 따옴표(0x92)가 섞인 경우
        let mut bytes = Vec::new();
        for _ in 0..8 {
            bytes.extend_from_slice(
                b"00:00:01,000 --> 00:00:02,000\r\nHello world, this is a subtitle line.\r\n",
            );
        }
        bytes.extend_from_slice(b"Don\x92t stop\r\n");
        let text = decode_text(&bytes, true).unwrap();
        assert!(text.contains("Don’t"), "{text}");
    }

    #[test]
    fn decodes_cp949_srt() {
        let mut bytes = b"1\r\n00:00:01,000 --> 00:00:02,000\r\n".to_vec();
        bytes.extend_from_slice(&[0xC7, 0xD1, 0xB1, 0xDB]);
        bytes.extend_from_slice(b"\r\n");
        let text = decode_text(&bytes, true).unwrap();
        assert!(text.contains("한글"), "{text}");
    }

    #[test]
    fn non_subtitle_windows1252_is_binary() {
        assert!(decode_text(b"Don\x92t", false).is_err());
    }
}
