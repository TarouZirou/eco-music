//! 昔のLinux（GTK1 / Motif / XMMS 風）のピクセルパーフェクト・レガシーテーマと 3D ベベル部品。
//!
//! - すべての角丸 (`corner_radius`)・ぼかし影 (`Shadow`)・ホバー補間アニメーション (`animation_time`) をゼロ化し、
//!   1px 整数座標のくっきりした立体ベベル線（ハイライト `#FFFFFF` / シャドウ `#808080`, `#404040`）のみで描画する。
//! - CPU ソフトウェアラスタライザの軸平行矩形高速経路にほぼ 100% 乗るため、見た目だけでなく描画負荷も最小になる。

use egui::{
	Color32, CornerRadius, Margin, Painter, Pos2, Rect, Response, Sense, Shadow, Stroke, Style, Ui,
	Vec2, Visuals, WidgetText,
};

/// クラシック X11 / GTK1 / Motif カラーパレット
pub mod palette {
	use egui::Color32;

	pub const BG: Color32 = Color32::from_rgb(0xD4, 0xD0, 0xC8);
	pub const BG_HOVER: Color32 = Color32::from_rgb(0xDF, 0xDC, 0xD5);
	pub const BG_ACTIVE: Color32 = Color32::from_rgb(0xC6, 0xC2, 0xBA);
	pub const HEADER_BG: Color32 = Color32::from_rgb(0x0A, 0x24, 0x6A);
	pub const HEADER_FG: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
	pub const WELL_BG: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
	pub const WELL_ALT: Color32 = Color32::from_rgb(0xF3, 0xF2, 0xEE);
	pub const SEL_BG: Color32 = Color32::from_rgb(0x0A, 0x24, 0x6A);
	pub const SEL_FG: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);

	pub const TEXT: Color32 = Color32::from_rgb(0x10, 0x10, 0x10);
	pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x4A, 0x4A, 0x4A);
	pub const TEXT_DISABLED: Color32 = Color32::from_rgb(0x7A, 0x78, 0x74);

	pub const BEVEL_LIGHT: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
	pub const BEVEL_INNER_LIGHT: Color32 = Color32::from_rgb(0xE8, 0xE5, 0xDF);
	pub const BEVEL_SHADOW: Color32 = Color32::from_rgb(0x80, 0x7D, 0x76);
	pub const BEVEL_DARK: Color32 = Color32::from_rgb(0x40, 0x3E, 0x3A);

	/// XMMS / クラシック音声プレーヤー風 LCD 表示部
	pub const LCD_BG: Color32 = Color32::from_rgb(0x14, 0x1B, 0x16);
	pub const LCD_TEXT: Color32 = Color32::from_rgb(0xE2, 0xF2, 0xE6);
	pub const LCD_GREEN: Color32 = Color32::from_rgb(0x4E, 0xE0, 0x68);
	pub const LCD_DIM: Color32 = Color32::from_rgb(0x2A, 0x3E, 0x30);
}

/// 矩形を論理 1px 整数グリッドへスナップする。
#[inline]
pub fn snap_rect(r: Rect) -> Rect {
	Rect::from_min_max(
		Pos2::new(r.min.x.floor(), r.min.y.floor()),
		Pos2::new(r.max.x.floor(), r.max.y.floor()),
	)
}

/// 1px 矩形の塗りつぶし（整数座標）。
#[inline]
fn fill_px(painter: &Painter, x0: f32, y0: f32, x1: f32, y1: f32, color: Color32) {
	if x1 > x0 && y1 > y0 {
		painter.rect_filled(
			Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1)),
			CornerRadius::ZERO,
			color,
		);
	}
}

/// 凸（浮き出し）2px クラシック 3D ベベル枠を描画する。
pub fn paint_raised_bevel(painter: &Painter, rect: Rect, fill: Color32) {
	let r = snap_rect(rect);
	let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
	if x1 - x0 < 4.0 || y1 - y0 < 4.0 {
		fill_px(painter, x0, y0, x1, y1, fill);
		return;
	}
	fill_px(painter, x0, y0, x1, y1, fill);
	// 外側: 上・左 = 白、下・右 = 濃灰
	fill_px(painter, x0, y0, x1 - 1.0, y0 + 1.0, palette::BEVEL_LIGHT);
	fill_px(painter, x0, y0, x0 + 1.0, y1 - 1.0, palette::BEVEL_LIGHT);
	fill_px(painter, x0, y1 - 1.0, x1, y1, palette::BEVEL_DARK);
	fill_px(painter, x1 - 1.0, y0, x1, y1, palette::BEVEL_DARK);
	// 内側: 上・左 = 淡灰、下・右 = 中灰
	fill_px(
		painter,
		x0 + 1.0,
		y0 + 1.0,
		x1 - 2.0,
		y0 + 2.0,
		palette::BEVEL_INNER_LIGHT,
	);
	fill_px(
		painter,
		x0 + 1.0,
		y0 + 1.0,
		x0 + 2.0,
		y1 - 2.0,
		palette::BEVEL_INNER_LIGHT,
	);
	fill_px(
		painter,
		x0 + 1.0,
		y1 - 2.0,
		x1 - 1.0,
		y1 - 1.0,
		palette::BEVEL_SHADOW,
	);
	fill_px(
		painter,
		x1 - 2.0,
		y0 + 1.0,
		x1 - 1.0,
		y1 - 1.0,
		palette::BEVEL_SHADOW,
	);
}

/// 凹（沈み込み）2px クラシック 3D ベベル枠を描画する（入力欄・リスト・LCD・サムネイル枠用）。
pub fn paint_sunken_bevel(painter: &Painter, rect: Rect, fill: Color32) {
	let r = snap_rect(rect);
	let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
	if x1 - x0 < 4.0 || y1 - y0 < 4.0 {
		fill_px(painter, x0, y0, x1, y1, fill);
		return;
	}
	fill_px(painter, x0, y0, x1, y1, fill);
	// 外側: 上・左 = 中灰、下・右 = 白
	fill_px(painter, x0, y0, x1 - 1.0, y0 + 1.0, palette::BEVEL_SHADOW);
	fill_px(painter, x0, y0, x0 + 1.0, y1 - 1.0, palette::BEVEL_SHADOW);
	fill_px(painter, x0, y1 - 1.0, x1, y1, palette::BEVEL_LIGHT);
	fill_px(painter, x1 - 1.0, y0, x1, y1, palette::BEVEL_LIGHT);
	// 内側: 上・左 = 濃灰、下・右 = 淡灰
	fill_px(
		painter,
		x0 + 1.0,
		y0 + 1.0,
		x1 - 2.0,
		y0 + 2.0,
		palette::BEVEL_DARK,
	);
	fill_px(
		painter,
		x0 + 1.0,
		y0 + 1.0,
		x0 + 2.0,
		y1 - 2.0,
		palette::BEVEL_DARK,
	);
	fill_px(
		painter,
		x0 + 1.0,
		y1 - 2.0,
		x1 - 1.0,
		y1 - 1.0,
		palette::BEVEL_INNER_LIGHT,
	);
	fill_px(
		painter,
		x1 - 2.0,
		y0 + 1.0,
		x1 - 1.0,
		y1 - 1.0,
		palette::BEVEL_INNER_LIGHT,
	);
}

/// 1px 薄い凹枠（ステータスバーの個別セル・仕切り枠用）。
pub fn paint_thin_sunken(painter: &Painter, rect: Rect, fill: Color32) {
	let r = snap_rect(rect);
	let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
	fill_px(painter, x0, y0, x1, y1, fill);
	if x1 - x0 >= 2.0 && y1 - y0 >= 2.0 {
		fill_px(painter, x0, y0, x1 - 1.0, y0 + 1.0, palette::BEVEL_SHADOW);
		fill_px(painter, x0, y0, x0 + 1.0, y1 - 1.0, palette::BEVEL_SHADOW);
		fill_px(painter, x0, y1 - 1.0, x1, y1, palette::BEVEL_LIGHT);
		fill_px(painter, x1 - 1.0, y0, x1, y1, palette::BEVEL_LIGHT);
	}
}

/// 2px 立体水平セパレータ（上 1px 影・下 1px ハイライト）。
pub fn etched_separator(ui: &mut Ui) {
	let width = ui.available_width().max(1.0);
	let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 4.0), Sense::hover());
	let r = snap_rect(rect);
	let y = r.min.y + 1.0;
	fill_px(ui.painter(), r.min.x, y, r.max.x, y + 1.0, palette::BEVEL_SHADOW);
	fill_px(
		ui.painter(),
		r.min.x,
		y + 1.0,
		r.max.x,
		y + 2.0,
		palette::BEVEL_LIGHT,
	);
}

/// クラシック 3D ベベル付きプッシュボタン（押下時に凹み＋文字が +1px 沈む）。
pub fn bevel_button(ui: &mut Ui, text: impl Into<WidgetText>) -> Response {
	let text = text.into();
	let padding = Vec2::new(9.0, 3.0);
	let galley = text.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button);
	let desired = Vec2::new(
		(galley.size().x + padding.x * 2.0).ceil().max(28.0),
		(galley.size().y + padding.y * 2.0).ceil().max(22.0),
	);
	let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
	if ui.is_rect_visible(rect) {
		let enabled = ui.is_enabled();
		let pressed = enabled && response.is_pointer_button_down_on();
		let hovered = enabled && response.hovered();
		let fill = if pressed {
			palette::BG_ACTIVE
		} else if hovered {
			palette::BG_HOVER
		} else {
			palette::BG
		};
		if pressed {
			paint_sunken_bevel(ui.painter(), rect, fill);
		} else {
			paint_raised_bevel(ui.painter(), rect, fill);
		}
		let r = snap_rect(rect);
		let shift = if pressed { Vec2::splat(1.0) } else { Vec2::ZERO };
		let text_pos = Pos2::new(
			(r.center().x - galley.size().x * 0.5).floor() + shift.x,
			(r.center().y - galley.size().y * 0.5).floor() + shift.y,
		);
		if enabled {
			ui.painter().galley(text_pos, galley, palette::TEXT);
		} else {
			// クラシック Motif / GTK1 風エッチング無効文字（+1px 白影＋灰文字）
			ui.painter()
				.galley(text_pos + Vec2::splat(1.0), galley.clone(), palette::BEVEL_LIGHT);
			ui.painter().galley(text_pos, galley, palette::TEXT_DISABLED);
		}
	}
	response
}

/// クラシック 13×13 凹チェックボックス。
pub fn legacy_checkbox(ui: &mut Ui, checked: &mut bool, label: &str) -> Response {
	let box_size = 13.0;
	let gap = 6.0;
	let galley = WidgetText::from(label).into_galley(
		ui,
		Some(egui::TextWrapMode::Truncate),
		(ui.available_width() - box_size - gap).max(20.0),
		egui::TextStyle::Body,
	);
	let height = galley.size().y.max(box_size).ceil() + 2.0;
	let width = (box_size + gap + galley.size().x).ceil();
	let (rect, mut response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
	if response.clicked() {
		*checked = !*checked;
		response.mark_changed();
	}
	if ui.is_rect_visible(rect) {
		let r = snap_rect(rect);
		let by = (r.center().y - box_size * 0.5).floor();
		let box_rect = Rect::from_min_size(Pos2::new(r.min.x, by), Vec2::splat(box_size));
		let box_fill = if response.is_pointer_button_down_on() {
			palette::BG
		} else {
			palette::WELL_BG
		};
		paint_sunken_bevel(ui.painter(), box_rect, box_fill);
		if *checked {
			// 1px ステップのピクセルパーフェクト・チェックマーク
			let px = box_rect.min.x + 3.0;
			let py = box_rect.min.y + 6.0;
			let p = ui.painter();
			fill_px(p, px, py, px + 1.0, py + 2.0, palette::TEXT);
			fill_px(p, px + 1.0, py + 1.0, px + 2.0, py + 3.0, palette::TEXT);
			fill_px(p, px + 2.0, py + 2.0, px + 3.0, py + 4.0, palette::TEXT);
			fill_px(p, px + 3.0, py + 1.0, px + 4.0, py + 3.0, palette::TEXT);
			fill_px(p, px + 4.0, py, px + 5.0, py + 2.0, palette::TEXT);
			fill_px(p, px + 5.0, py - 1.0, px + 6.0, py + 1.0, palette::TEXT);
			fill_px(p, px + 6.0, py - 2.0, px + 7.0, py, palette::TEXT);
		}
		let ty = (r.center().y - galley.size().y * 0.5).floor();
		ui.painter()
			.galley(Pos2::new(r.min.x + box_size + gap, ty), galley, palette::TEXT);
	}
	response
}

/// クラシック LCD セグメント進捗バー（幅いっぱい、高さ 9px）。
pub fn lcd_progress_bar(ui: &mut Ui, fraction: f32) {
	let width = ui.available_width().max(24.0).floor();
	let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 9.0), Sense::hover());
	let r = snap_rect(rect);
	let p = ui.painter();
	// 1px 凹フレーム
	fill_px(p, r.min.x, r.min.y, r.max.x, r.max.y, palette::LCD_BG);
	fill_px(p, r.min.x, r.min.y, r.max.x, r.min.y + 1.0, palette::BEVEL_DARK);
	fill_px(p, r.min.x, r.min.y, r.min.x + 1.0, r.max.y, palette::BEVEL_DARK);
	fill_px(p, r.min.x, r.max.y - 1.0, r.max.x, r.max.y, palette::LCD_DIM);
	fill_px(p, r.max.x - 1.0, r.min.y, r.max.x, r.max.y, palette::LCD_DIM);

	let inner_x0 = r.min.x + 2.0;
	let inner_y0 = r.min.y + 2.0;
	let inner_y1 = r.max.y - 2.0;
	let inner_w = (r.max.x - 2.0 - inner_x0).max(0.0);
	let fill_w = (inner_w * fraction.clamp(0.0, 1.0)).floor();
	// 4px セグメント＋1px 隙間（クラシック LED メーター風）
	let mut x = inner_x0;
	while x + 1.0 < inner_x0 + inner_w {
		let seg_x1 = (x + 4.0).min(inner_x0 + inner_w);
		let color = if x < inner_x0 + fill_w {
			palette::LCD_GREEN
		} else {
			palette::LCD_DIM
		};
		fill_px(p, x, inner_y0, seg_x1, inner_y1, color);
		x += 5.0;
	}
}

/// `egui::Context` 全体にレガシー Linux（角丸0・影0・アニメ0・フェザリング0）スタイルを適用する。
pub fn apply_legacy_style(ctx: &egui::Context) {
	// フェザリング（矩形周囲のアンチエイリアス縁取り）を無効化し、1px整数境界を完全シャープに描画する
	ctx.tessellation_options_mut(|opts| {
		opts.feathering = false;
		opts.round_text_to_pixels = true;
	});
	ctx.global_style_mut(|style: &mut Style| {
		style.animation_time = 0.0;
		style.spacing.item_spacing = Vec2::new(6.0, 4.0);
		style.spacing.button_padding = Vec2::new(8.0, 3.0);
		style.spacing.window_margin = Margin::same(6);
		style.spacing.scroll = egui::style::ScrollStyle::solid();
		style.spacing.scroll.bar_width = 13.0;
		style.spacing.scroll.bar_inner_margin = 1.0;
		style.spacing.scroll.bar_outer_margin = 1.0;
		style.spacing.scroll.handle_min_length = 20.0;

		let mut v = Visuals::light();
		v.panel_fill = palette::BG;
		v.window_fill = palette::BG;
		v.faint_bg_color = palette::WELL_ALT;
		v.extreme_bg_color = palette::WELL_BG;
		v.code_bg_color = palette::WELL_BG;
		v.override_text_color = None;
		v.window_corner_radius = CornerRadius::ZERO;
		v.menu_corner_radius = CornerRadius::ZERO;
		v.window_shadow = Shadow::NONE;
		v.popup_shadow = Shadow::NONE;
		v.window_stroke = Stroke::new(1.0, palette::BEVEL_DARK);
		v.selection.bg_fill = palette::SEL_BG;
		v.selection.stroke = Stroke::new(1.0, palette::SEL_FG);

		v.widgets.noninteractive.bg_fill = palette::BG;
		v.widgets.noninteractive.weak_bg_fill = palette::BG;
		v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette::BEVEL_SHADOW);
		v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette::TEXT);
		v.widgets.noninteractive.corner_radius = CornerRadius::ZERO;

		v.widgets.inactive.bg_fill = palette::BG;
		v.widgets.inactive.weak_bg_fill = palette::BG;
		v.widgets.inactive.bg_stroke = Stroke::new(1.0, palette::BEVEL_DARK);
		v.widgets.inactive.fg_stroke = Stroke::new(1.0, palette::TEXT);
		v.widgets.inactive.corner_radius = CornerRadius::ZERO;

		v.widgets.hovered.bg_fill = palette::BG_HOVER;
		v.widgets.hovered.weak_bg_fill = palette::BG_HOVER;
		v.widgets.hovered.bg_stroke = Stroke::new(1.0, palette::BEVEL_DARK);
		v.widgets.hovered.fg_stroke = Stroke::new(1.0, palette::TEXT);
		v.widgets.hovered.corner_radius = CornerRadius::ZERO;
		v.widgets.hovered.expansion = 0.0;

		v.widgets.active.bg_fill = palette::BG_ACTIVE;
		v.widgets.active.weak_bg_fill = palette::BG_ACTIVE;
		v.widgets.active.bg_stroke = Stroke::new(1.0, palette::BEVEL_DARK);
		v.widgets.active.fg_stroke = Stroke::new(1.0, palette::TEXT);
		v.widgets.active.corner_radius = CornerRadius::ZERO;
		v.widgets.active.expansion = 0.0;

		v.widgets.open.bg_fill = palette::BG_ACTIVE;
		v.widgets.open.weak_bg_fill = palette::BG_ACTIVE;
		v.widgets.open.bg_stroke = Stroke::new(1.0, palette::BEVEL_DARK);
		v.widgets.open.fg_stroke = Stroke::new(1.0, palette::TEXT);
		v.widgets.open.corner_radius = CornerRadius::ZERO;

		style.visuals = v;
	});
}
