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
	pub const WELL_HOVER: Color32 = Color32::from_rgb(0xE6, 0xEE, 0xF8);
	pub const WELL_PLAYING: Color32 = Color32::from_rgb(0xE4, 0xF4, 0xE8);
	pub const SEL_BG: Color32 = Color32::from_rgb(0x0A, 0x24, 0x6A);
	pub const SEL_FG: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);

	pub const TEXT: Color32 = Color32::from_rgb(0x10, 0x10, 0x10);
	pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x3A, 0x38, 0x34);
	pub const TEXT_HINT: Color32 = Color32::from_rgb(0x52, 0x50, 0x4C);
	pub const TEXT_DISABLED: Color32 = Color32::from_rgb(0x74, 0x72, 0x6E);
	pub const TEXT_ERROR: Color32 = Color32::from_rgb(0x9E, 0x11, 0x11);
	pub const PLAYING_ACCENT: Color32 = Color32::from_rgb(0x13, 0x6F, 0x32);
	pub const FOCUS_RING: Color32 = Color32::from_rgb(0x0A, 0x24, 0x6A);
	pub const FOCUS_RING_ON_DARK: Color32 = Color32::from_rgb(0x4E, 0xE0, 0x68);

	pub const BEVEL_LIGHT: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
	pub const BEVEL_INNER_LIGHT: Color32 = Color32::from_rgb(0xE8, 0xE5, 0xDF);
	pub const BEVEL_SHADOW: Color32 = Color32::from_rgb(0x80, 0x7D, 0x76);
	pub const BEVEL_DARK: Color32 = Color32::from_rgb(0x40, 0x3E, 0x3A);

	/// XMMS / クラシック音声プレーヤー風 LCD 表示部
	pub const LCD_BG: Color32 = Color32::from_rgb(0x14, 0x1B, 0x16);
	pub const LCD_TEXT: Color32 = Color32::from_rgb(0xEA, 0xF7, 0xEE);
	pub const LCD_GREEN: Color32 = Color32::from_rgb(0x4E, 0xE0, 0x68);
	pub const LCD_DIM: Color32 = Color32::from_rgb(0x2A, 0x3E, 0x30);
	pub const LCD_ICON_IDLE: Color32 = Color32::from_rgb(0x42, 0x63, 0x4C);
	/// A-B 区間リピート用マーカー（始点: 赤、終点: 青 — LCD 背景に対して WCAG AA > 5:1）
	pub const AB_START: Color32 = Color32::from_rgb(0xFF, 0x52, 0x52);
	pub const AB_END: Color32 = Color32::from_rgb(0x5A, 0xA0, 0xFF);
	pub const AB_RANGE_DIM: Color32 = Color32::from_rgb(0x30, 0x56, 0x46);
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

/// クラシック 1px 点線フォーカス枠（キーボード操作時の視認性を確保、CPU 矩形高速経路に完全適合）。
pub fn paint_focus_rect(painter: &Painter, rect: Rect, color: Color32) {
	let r = snap_rect(rect);
	let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
	if x1 - x0 < 4.0 || y1 - y0 < 4.0 {
		return;
	}
	let mut x = x0;
	while x < x1 {
		fill_px(painter, x, y0, (x + 1.0).min(x1), y0 + 1.0, color);
		fill_px(painter, x, y1 - 1.0, (x + 1.0).min(x1), y1, color);
		x += 2.0;
	}
	let mut y = y0 + 2.0;
	while y < y1 - 1.0 {
		fill_px(painter, x0, y, x0 + 1.0, (y + 1.0).min(y1), color);
		fill_px(painter, x1 - 1.0, y, x1, (y + 1.0).min(y1), color);
		y += 2.0;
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

/// 2px 立体垂直セパレータ（左 1px 影・右 1px ハイライト、ツールバーグループ区切り用）。
pub fn etched_vseparator(ui: &mut Ui, height: f32) {
	let (rect, _) = ui.allocate_exact_size(Vec2::new(6.0, height), Sense::hover());
	let r = snap_rect(rect);
	let x = (r.center().x - 1.0).floor();
	let y0 = r.min.y + 2.0;
	let y1 = (r.max.y - 2.0).max(y0 + 1.0);
	fill_px(ui.painter(), x, y0, x + 1.0, y1, palette::BEVEL_SHADOW);
	fill_px(ui.painter(), x + 1.0, y0, x + 2.0, y1, palette::BEVEL_LIGHT);
}

/// クラシック 3D ベベル付きプッシュボタン（押下時に凹み＋文字が +1px 沈む、フォーカス枠＆ポインタ対応）。
pub fn bevel_button(ui: &mut Ui, text: impl Into<WidgetText>) -> Response {
	let text = text.into();
	let padding = Vec2::new(10.0, 4.0);
	let galley = text.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button);
	let desired = Vec2::new(
		(galley.size().x + padding.x * 2.0).ceil().max(32.0),
		(galley.size().y + padding.y * 2.0).ceil().max(26.0),
	);
	let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
	let enabled = ui.is_enabled();
	let response = if enabled {
		response.on_hover_cursor(egui::CursorIcon::PointingHand)
	} else {
		response
	};
	if ui.is_rect_visible(rect) {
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
			if response.has_focus() {
				paint_focus_rect(ui.painter(), r.shrink(3.0), palette::FOCUS_RING);
			}
		} else {
			// クラシック Motif / GTK1 風エッチング無効文字（+1px 白影＋灰文字）
			ui.painter()
				.galley(text_pos + Vec2::splat(1.0), galley.clone(), palette::BEVEL_LIGHT);
			ui.painter().galley(text_pos, galley, palette::TEXT_DISABLED);
		}
	}
	response
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbMarker {
	Start,
	End,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SeekBarResult {
	pub seek_to: Option<f64>,
	pub ab_changed: bool,
}

/// クラシック LCD セグメント・インタラクティブシークバー（A-B 区間マーカー付き、幅いっぱい、高さ 14px）。
/// - 左クリック／ドラッグ: 再生位置シーク（赤 A / 青 B マーカー近傍なら直接ドラッグ移動）
/// - 右クリック または Shift+左クリック: 赤 A（始点）→ 青 B（終点）→ 解除 の順にシークバー上で設定
#[allow(clippy::too_many_arguments)]
pub fn lcd_seek_bar(
	ui: &mut Ui,
	position: f64,
	duration: f64,
	scrub_pos: &mut Option<f64>,
	ab_start: &mut Option<f64>,
	ab_end: &mut Option<f64>,
	ab_drag: &mut Option<AbMarker>,
	can_seek: bool,
	tooltip: &str,
) -> SeekBarResult {
	let width = ui.available_width().max(24.0).floor();
	let sense = if can_seek && duration > 0.5 {
		Sense::click_and_drag()
	} else {
		Sense::hover()
	};
	let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 16.0), sense);
	let response = if can_seek && duration > 0.5 {
		response.on_hover_cursor(egui::CursorIcon::PointingHand)
	} else {
		response
	};
	let r = snap_rect(rect);
	let inner_x0 = r.min.x + 2.0;
	let inner_x1 = (r.max.x - 2.0).max(inner_x0 + 1.0);
	let inner_y0 = r.min.y + 2.0;
	let inner_y1 = r.max.y - 2.0;
	let inner_w = (inner_x1 - inner_x0).max(1.0);

	let mut res = SeekBarResult::default();
	let secs_to_x = |secs: f64| -> f32 {
		let f = if duration > 0.0 {
			(secs / duration).clamp(0.0, 1.0) as f32
		} else {
			0.0
		};
		(inner_x0 + inner_w * f).clamp(inner_x0, inner_x1 - 1.0).floor()
	};
	let pointer_pos = response.interact_pointer_pos().or_else(|| response.hover_pos());
	let pointer_secs = pointer_pos.map(|pos| {
		let f = ((pos.x - inner_x0) / inner_w).clamp(0.0, 1.0) as f64;
		f * duration.max(0.0)
	});

	if can_seek && duration > 0.5 {
		let shift_click = response.clicked() && ui.input(|i| i.modifiers.shift);
		if response.secondary_clicked() || shift_click {
			if let Some(secs) = pointer_secs {
				let clamped = secs.clamp(0.0, duration);
				if ab_start.is_none() {
					*ab_start = Some(clamped);
				} else if ab_end.is_none() {
					let a = ab_start.unwrap_or(0.0);
					let (lo, hi) = if clamped >= a { (a, clamped) } else { (clamped, a) };
					let hi = (hi.max(lo + 0.5)).min(duration);
					let lo = lo.min((hi - 0.5).max(0.0));
					*ab_start = Some(lo);
					*ab_end = Some(hi);
				} else {
					*ab_start = None;
					*ab_end = None;
				}
				res.ab_changed = true;
			}
		} else {
			if response.drag_started_by(egui::PointerButton::Primary)
				&& let Some(pos) = pointer_pos
			{
				let hit_a = ab_start.is_some_and(|a| (pos.x - secs_to_x(a)).abs() <= 7.0);
				let hit_b = ab_end.is_some_and(|b| (pos.x - secs_to_x(b)).abs() <= 7.0);
				*ab_drag = if hit_a && (!hit_b || pos.x <= secs_to_x(ab_start.unwrap_or(0.0))) {
					Some(AbMarker::Start)
				} else if hit_b {
					Some(AbMarker::End)
				} else {
					None
				};
			}

			if let Some(marker) = *ab_drag {
				if response.dragged() {
					if let Some(secs) = pointer_secs {
						let clamped = secs.clamp(0.0, duration);
						match marker {
							AbMarker::Start => {
								if let Some(b) = *ab_end {
									if clamped > b {
										*ab_start = Some(b);
										*ab_end = Some(clamped);
										*ab_drag = Some(AbMarker::End);
									} else {
										*ab_start = Some(clamped);
									}
								} else {
									*ab_start = Some(clamped);
								}
							}
							AbMarker::End => {
								if let Some(a) = *ab_start {
									if clamped < a {
										*ab_end = Some(a);
										*ab_start = Some(clamped);
										*ab_drag = Some(AbMarker::Start);
									} else {
										*ab_end = Some(clamped);
									}
								} else {
									*ab_end = Some(clamped);
								}
							}
						}
						res.ab_changed = true;
					}
				} else if response.drag_stopped() {
					*ab_drag = None;
					res.ab_changed = true;
				}
			} else if response.dragged() {
				if let Some(secs) = pointer_secs {
					*scrub_pos = Some(secs);
				}
			} else if response.drag_stopped() {
				if let Some(secs) = scrub_pos.take().or(pointer_secs) {
					res.seek_to = Some(secs.clamp(0.0, (duration - 0.5).max(0.0)));
				}
			} else if response.clicked() {
				*scrub_pos = None;
				if let Some(secs) = pointer_secs {
					res.seek_to = Some(secs.clamp(0.0, (duration - 0.5).max(0.0)));
				}
			}
		}
	} else {
		*scrub_pos = None;
		*ab_drag = None;
	}

	let display_pos = scrub_pos.unwrap_or(position);
	let fraction = if duration > 0.0 {
		(display_pos / duration).clamp(0.0, 1.0) as f32
	} else {
		0.0
	};

	let p = ui.painter();
	// 1px 凹フレーム
	fill_px(p, r.min.x, r.min.y, r.max.x, r.max.y, palette::LCD_BG);
	fill_px(p, r.min.x, r.min.y, r.max.x, r.min.y + 1.0, palette::BEVEL_DARK);
	fill_px(p, r.min.x, r.min.y, r.min.x + 1.0, r.max.y, palette::BEVEL_DARK);
	fill_px(p, r.min.x, r.max.y - 1.0, r.max.x, r.max.y, palette::LCD_DIM);
	fill_px(p, r.max.x - 1.0, r.min.y, r.max.x, r.max.y, palette::LCD_DIM);

	let ab_span = match (*ab_start, *ab_end) {
		(Some(a), Some(b)) if duration > 0.5 => Some((secs_to_x(a.min(b)), secs_to_x(a.max(b)))),
		_ => None,
	};

	let fill_w = (inner_w * fraction).floor();
	// 4px セグメント＋1px 隙間（クラシック LED メーター風）
	let mut x = inner_x0;
	while x + 1.0 < inner_x1 {
		let seg_x1 = (x + 4.0).min(inner_x1);
		let in_ab = ab_span.is_some_and(|(ax, bx)| seg_x1 > ax && x < bx);
		let color = if x < inner_x0 + fill_w {
			palette::LCD_GREEN
		} else if in_ab {
			palette::AB_RANGE_DIM
		} else {
			palette::LCD_DIM
		};
		fill_px(p, x, inner_y0, seg_x1, inner_y1, color);
		x += 5.0;
	}

	// A-B 区間の上下ハイライト帯
	if let Some((ax, bx)) = ab_span
		&& bx > ax
	{
		fill_px(p, ax, r.min.y + 1.0, bx, r.min.y + 2.0, palette::LCD_TEXT);
		fill_px(p, ax, r.max.y - 2.0, bx, r.max.y - 1.0, palette::LCD_TEXT);
	}

	// シーク可能時は現在位置（またはドラッグ位置）に明るい 3px ツマミマーカーを表示
	if can_seek && duration > 0.5 {
		let knob_x = (inner_x0 + fill_w).clamp(inner_x0 + 1.0, inner_x1 - 2.0).floor();
		fill_px(
			p,
			knob_x - 1.0,
			r.min.y + 1.0,
			knob_x + 2.0,
			r.max.y - 1.0,
			palette::LCD_TEXT,
		);
	}

	// 始点 A（赤）マーカー描画
	if let Some(a) = *ab_start
		&& duration > 0.5
	{
		let ax = secs_to_x(a).clamp(inner_x0 + 1.0, inner_x1 - 2.0);
		fill_px(p, ax - 1.0, r.min.y, ax + 2.0, r.max.y, palette::AB_START);
		fill_px(p, ax - 2.0, r.min.y, ax + 3.0, r.min.y + 3.0, palette::AB_START);
	}
	// 終点 B（青）マーカー描画
	if let Some(b) = *ab_end
		&& duration > 0.5
	{
		let bx = secs_to_x(b).clamp(inner_x0 + 1.0, inner_x1 - 2.0);
		fill_px(p, bx - 1.0, r.min.y, bx + 2.0, r.max.y, palette::AB_END);
		fill_px(p, bx - 2.0, r.max.y - 3.0, bx + 3.0, r.max.y, palette::AB_END);
	}

	// キーボードフォーカス時の左右キーシーク（±5秒）
	if can_seek && duration > 0.5 && response.has_focus() {
		let step = if ui.input(|i| i.modifiers.shift) {
			15.0
		} else {
			5.0
		};
		if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
			res.seek_to = Some((position - step).clamp(0.0, (duration - 0.5).max(0.0)));
		} else if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
			res.seek_to = Some((position + step).clamp(0.0, (duration - 0.5).max(0.0)));
		}
	}

	if can_seek
		&& duration > 0.5
		&& let Some(secs) = pointer_secs
		&& (response.hovered() || response.dragged())
	{
		let t = secs.max(0.0) as u64;
		response.clone().on_hover_text(format!("{}:{:02} · {tooltip}", t / 60, t % 60));
	}
	if response.has_focus() {
		paint_focus_rect(p, r.shrink(1.0), palette::FOCUS_RING_ON_DARK);
	}

	res
}

/// トランスポート・モード切替・音量用のベクタ／ピクセル記号アイコン。
/// フォント欠落（□豆腐）を起こさず 1x / 1.5x / 2x の全解像度で鮮明に描画する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
	/// ▶（再生・最初から開始）
	Play,
	/// |◀（前の曲）
	Prev,
	/// ▶❚❚（再生/一時停止トグル — 停止・一時停止中表示、Play とは明確に別記号）
	PlayPause,
	/// ❚❚（一時停止 — 再生中表示、Play とは明確に別記号）
	Pause,
	/// ▶|（次の曲）
	Next,
	/// ■（停止）
	Stop,
	/// 交差矢印（Spotify / YouTube Music 風シャッフル記号）
	Shuffle,
	/// ループ矢印（リピート OFF / 全曲リピート）
	Repeat,
	/// ループ矢印＋「1」（1曲リピート）
	RepeatOne,
	/// ループ矢印＋赤始点・青終点バー（A-B 区間リピート）
	RepeatAb,
	/// スピーカー（音量オン）
	VolumeHigh,
	/// スピーカー＋×（ミュート）
	VolumeMuted,
}

/// 記号アイコン付きクラシック 3D ベベルボタン。
/// `active == true` の場合は押下済み凹スタイル＋濃紺アクセント＋下部ドットで ON 状態を明示する。
pub fn icon_button(
	ui: &mut Ui,
	icon: Icon,
	active: bool,
	size: Vec2,
	tooltip: &str,
) -> Response {
	let (rect, response) = ui.allocate_exact_size(size, Sense::click());
	let enabled = ui.is_enabled();
	let response = if enabled {
		response.on_hover_cursor(egui::CursorIcon::PointingHand)
	} else {
		response
	};
	if ui.is_rect_visible(rect) {
		let pressed = enabled && response.is_pointer_button_down_on();
		let hovered = enabled && response.hovered();
		let sunken = pressed || active;
		let fill = if pressed {
			palette::BG_ACTIVE
		} else if active {
			palette::BEVEL_INNER_LIGHT
		} else if hovered {
			palette::BG_HOVER
		} else {
			palette::BG
		};
		if sunken {
			paint_sunken_bevel(ui.painter(), rect, fill);
		} else {
			paint_raised_bevel(ui.painter(), rect, fill);
		}
		let r = snap_rect(rect);
		let shift = if sunken { Vec2::splat(1.0) } else { Vec2::ZERO };
		let active_lift = if active { -1.5 } else { 0.0 };
		let center = Pos2::new(
			r.center().x.floor() + shift.x,
			r.center().y.floor() + shift.y + active_lift,
		);
		if enabled {
			let col = if active {
				palette::HEADER_BG
			} else {
				palette::TEXT
			};
			paint_icon(ui.painter(), icon, center, col);
			// Spotify / YouTube Music 風のアクティブ状態インジケータバー（ベベルと干渉しない位置）
			if active {
				fill_px(
					ui.painter(),
					r.center().x.floor() - 3.0,
					r.max.y - 4.0,
					r.center().x.floor() + 3.0,
					r.max.y - 2.0,
					palette::HEADER_BG,
				);
			}
			if response.has_focus() {
				paint_focus_rect(ui.painter(), r.shrink(3.0), palette::FOCUS_RING);
			}
		} else {
			paint_icon(
				ui.painter(),
				icon,
				center + Vec2::splat(1.0),
				palette::BEVEL_LIGHT,
			);
			paint_icon(ui.painter(), icon, center, palette::TEXT_DISABLED);
		}
	}
	response.on_hover_text(tooltip)
}

fn paint_icon(p: &Painter, icon: Icon, c: Pos2, col: Color32) {
	let stroke = Stroke::new(1.5, col);
	match icon {
		Icon::Play => {
			// ▶
			let pts = vec![
				Pos2::new(c.x - 4.0, c.y - 5.5),
				Pos2::new(c.x + 5.5, c.y),
				Pos2::new(c.x - 4.0, c.y + 5.5),
			];
			p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
		}
		Icon::Prev => {
			// |◀
			fill_px(p, c.x - 5.5, c.y - 5.0, c.x - 3.5, c.y + 5.0, col);
			let pts = vec![
				Pos2::new(c.x + 5.0, c.y - 5.0),
				Pos2::new(c.x - 2.5, c.y),
				Pos2::new(c.x + 5.0, c.y + 5.0),
			];
			p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
		}
		Icon::PlayPause => {
			// ▶❚❚（再生ボタン ▶ とは明確に別記号）
			let tri = vec![
				Pos2::new(c.x - 7.0, c.y - 4.5),
				Pos2::new(c.x - 0.5, c.y),
				Pos2::new(c.x - 7.0, c.y + 4.5),
			];
			p.add(egui::Shape::convex_polygon(tri, col, Stroke::NONE));
			fill_px(p, c.x + 1.5, c.y - 4.5, c.x + 3.5, c.y + 4.5, col);
			fill_px(p, c.x + 5.0, c.y - 4.5, c.x + 7.0, c.y + 4.5, col);
		}
		Icon::Pause => {
			// ❚❚
			fill_px(p, c.x - 4.5, c.y - 5.0, c.x - 1.5, c.y + 5.0, col);
			fill_px(p, c.x + 1.5, c.y - 5.0, c.x + 4.5, c.y + 5.0, col);
		}
		Icon::Next => {
			// ▶|
			let pts = vec![
				Pos2::new(c.x - 5.0, c.y - 5.0),
				Pos2::new(c.x + 2.5, c.y),
				Pos2::new(c.x - 5.0, c.y + 5.0),
			];
			p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
			fill_px(p, c.x + 3.5, c.y - 5.0, c.x + 5.5, c.y + 5.0, col);
		}
		Icon::Stop => {
			// ■
			fill_px(p, c.x - 4.5, c.y - 4.5, c.x + 4.5, c.y + 4.5, col);
		}
		Icon::Shuffle => {
			// Spotify / YouTube Music 風の交差矢印
			p.line_segment(
				[Pos2::new(c.x - 6.5, c.y - 3.5), Pos2::new(c.x - 2.5, c.y - 3.5)],
				stroke,
			);
			p.line_segment(
				[Pos2::new(c.x - 2.5, c.y - 3.5), Pos2::new(c.x + 2.0, c.y + 3.5)],
				stroke,
			);
			p.line_segment(
				[Pos2::new(c.x + 2.0, c.y + 3.5), Pos2::new(c.x + 5.0, c.y + 3.5)],
				stroke,
			);
			p.line_segment(
				[Pos2::new(c.x - 6.5, c.y + 3.5), Pos2::new(c.x - 2.5, c.y + 3.5)],
				stroke,
			);
			p.line_segment(
				[Pos2::new(c.x - 2.5, c.y + 3.5), Pos2::new(c.x + 2.0, c.y - 3.5)],
				stroke,
			);
			p.line_segment(
				[Pos2::new(c.x + 2.0, c.y - 3.5), Pos2::new(c.x + 5.0, c.y - 3.5)],
				stroke,
			);
			// 右上・右下の矢じり
			let top_head = vec![
				Pos2::new(c.x + 3.5, c.y - 6.0),
				Pos2::new(c.x + 7.0, c.y - 3.5),
				Pos2::new(c.x + 3.5, c.y - 1.0),
			];
			let bot_head = vec![
				Pos2::new(c.x + 3.5, c.y + 1.0),
				Pos2::new(c.x + 7.0, c.y + 3.5),
				Pos2::new(c.x + 3.5, c.y + 6.0),
			];
			p.add(egui::Shape::convex_polygon(top_head, col, Stroke::NONE));
			p.add(egui::Shape::convex_polygon(bot_head, col, Stroke::NONE));
		}
		Icon::Repeat | Icon::RepeatOne | Icon::RepeatAb => {
			// Spotify / YouTube Music 風の循環矢印ループ
			let y_top = c.y - 4.0;
			let y_bot = c.y + 4.0;
			let x_l = c.x - 6.0;
			let x_r = c.x + 6.0;
			// 上辺（左→右）と左縦立ち上がり
			p.line_segment([Pos2::new(x_l, c.y - 0.5), Pos2::new(x_l, y_top)], stroke);
			p.line_segment([Pos2::new(x_l, y_top), Pos2::new(x_r - 2.0, y_top)], stroke);
			let top_head = vec![
				Pos2::new(x_r - 3.5, y_top - 2.5),
				Pos2::new(x_r + 0.5, y_top),
				Pos2::new(x_r - 3.5, y_top + 2.5),
			];
			p.add(egui::Shape::convex_polygon(top_head, col, Stroke::NONE));
			// 下辺（右→左）と右縦立ち下がり
			p.line_segment([Pos2::new(x_r, c.y + 0.5), Pos2::new(x_r, y_bot)], stroke);
			p.line_segment([Pos2::new(x_r, y_bot), Pos2::new(x_l + 2.0, y_bot)], stroke);
			let bot_head = vec![
				Pos2::new(x_l + 3.5, y_bot - 2.5),
				Pos2::new(x_l - 0.5, y_bot),
				Pos2::new(x_l + 3.5, y_bot + 2.5),
			];
			p.add(egui::Shape::convex_polygon(bot_head, col, Stroke::NONE));
			// 1曲リピート時は中央にピクセルパーフェクトな「1」バッジを描画
			if matches!(icon, Icon::RepeatOne) {
				fill_px(p, c.x - 0.5, c.y - 2.5, c.x + 1.0, c.y + 2.5, col);
				fill_px(p, c.x - 2.0, c.y - 1.5, c.x - 0.5, c.y - 0.5, col);
				fill_px(p, c.x - 2.0, c.y + 1.5, c.x + 2.5, c.y + 2.5, col);
			} else if matches!(icon, Icon::RepeatAb) {
				// A-B 区間リピート時は中央に始点(赤)と終点(青)の2本マーカー＋接続バーを描画
				fill_px(p, c.x - 3.5, c.y - 2.0, c.x - 1.5, c.y + 2.0, palette::AB_START);
				fill_px(p, c.x - 1.0, c.y - 0.5, c.x + 1.0, c.y + 0.5, col);
				fill_px(p, c.x + 1.5, c.y - 2.0, c.x + 3.5, c.y + 2.0, palette::AB_END);
			}
		}
		Icon::VolumeHigh => {
			// スピーカー本体
			fill_px(p, c.x - 6.0, c.y - 2.5, c.x - 3.0, c.y + 2.5, col);
			let cone = vec![
				Pos2::new(c.x - 3.5, c.y - 2.5),
				Pos2::new(c.x + 0.5, c.y - 5.5),
				Pos2::new(c.x + 0.5, c.y + 5.5),
				Pos2::new(c.x - 3.5, c.y + 2.5),
			];
			p.add(egui::Shape::convex_polygon(cone, col, Stroke::NONE));
			// 音波 2 本
			p.line_segment(
				[Pos2::new(c.x + 2.5, c.y - 2.5), Pos2::new(c.x + 3.5, c.y)],
				stroke,
			);
			p.line_segment(
				[Pos2::new(c.x + 3.5, c.y), Pos2::new(c.x + 2.5, c.y + 2.5)],
				stroke,
			);
			p.line_segment(
				[Pos2::new(c.x + 5.0, c.y - 4.5), Pos2::new(c.x + 6.5, c.y)],
				stroke,
			);
			p.line_segment(
				[Pos2::new(c.x + 6.5, c.y), Pos2::new(c.x + 5.0, c.y + 4.5)],
				stroke,
			);
		}
		Icon::VolumeMuted => {
			fill_px(p, c.x - 6.0, c.y - 2.5, c.x - 3.0, c.y + 2.5, col);
			let cone = vec![
				Pos2::new(c.x - 3.5, c.y - 2.5),
				Pos2::new(c.x + 0.5, c.y - 5.5),
				Pos2::new(c.x + 0.5, c.y + 5.5),
				Pos2::new(c.x - 3.5, c.y + 2.5),
			];
			p.add(egui::Shape::convex_polygon(cone, col, Stroke::NONE));
			p.line_segment(
				[Pos2::new(c.x + 2.5, c.y - 3.0), Pos2::new(c.x + 6.5, c.y + 3.0)],
				stroke,
			);
			p.line_segment(
				[Pos2::new(c.x + 6.5, c.y - 3.0), Pos2::new(c.x + 2.5, c.y + 3.0)],
				stroke,
			);
		}
	}
}

/// クラシック Motif / XMMS 風 3D ベベル音量スライダー（0.0..=1.0、キーボード操作＆フォーカス枠対応）。
pub fn legacy_volume_slider(ui: &mut Ui, volume: &mut f32, width: f32, tooltip: &str) -> Response {
	let height = 26.0;
	let (rect, mut response) =
		ui.allocate_exact_size(Vec2::new(width.max(48.0), height), Sense::click_and_drag());
	response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
	let r = snap_rect(rect);
	let thumb_w = 10.0;
	let track_x0 = r.min.x + thumb_w * 0.5;
	let track_x1 = (r.max.x - thumb_w * 0.5).max(track_x0 + 1.0);

	if (response.clicked() || response.dragged())
		&& let Some(pos) = response.interact_pointer_pos()
	{
		let new_val = ((pos.x - track_x0) / (track_x1 - track_x0)).clamp(0.0, 1.0);
		if (new_val - *volume).abs() > 1e-4 {
			*volume = new_val;
			response.mark_changed();
		}
	}
	if response.has_focus() {
		let delta = if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
			-0.05
		} else if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
			0.05
		} else {
			0.0
		};
		if delta != 0.0 {
			let new_val = (*volume + delta).clamp(0.0, 1.0);
			if (new_val - *volume).abs() > 1e-4 {
				*volume = new_val;
				response.mark_changed();
			}
		}
	}

	if ui.is_rect_visible(rect) {
		let cy = r.center().y.floor();
		let groove = Rect::from_min_max(
			Pos2::new(r.min.x + 1.0, cy - 3.0),
			Pos2::new(r.max.x - 1.0, cy + 3.0),
		);
		paint_sunken_bevel(ui.painter(), groove, palette::WELL_BG);

		let frac = volume.clamp(0.0, 1.0);
		let thumb_cx = (track_x0 + (track_x1 - track_x0) * frac).round();
		if thumb_cx > groove.min.x + 2.0 {
			fill_px(
				ui.painter(),
				groove.min.x + 2.0,
				groove.min.y + 2.0,
				thumb_cx.min(groove.max.x - 2.0),
				groove.max.y - 2.0,
				palette::HEADER_BG,
			);
		}
		let thumb = Rect::from_min_max(
			Pos2::new((thumb_cx - thumb_w * 0.5).floor(), cy - 9.0),
			Pos2::new((thumb_cx + thumb_w * 0.5).floor(), cy + 9.0),
		);
		let thumb_fill = if response.is_pointer_button_down_on() {
			palette::BG_ACTIVE
		} else if response.hovered() {
			palette::BG_HOVER
		} else {
			palette::BG
		};
		paint_raised_bevel(ui.painter(), thumb, thumb_fill);
		if response.has_focus() {
			paint_focus_rect(ui.painter(), r.shrink(1.0), palette::FOCUS_RING);
		}
	}
	response.on_hover_text(tooltip)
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
		v.weak_text_alpha = 1.0;
		v.weak_text_color = Some(palette::TEXT_HINT);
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
