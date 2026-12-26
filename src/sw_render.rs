//! Pure-Rust CPUソフトウェアラスタライザ（egui `ClippedPrimitive` → XRGB8888 フレームバッファ）。
//!
//! OpenGL / Vulkan / EGL / Mesa / LLVM / GPUドライバを一切ロードせず、
//! `softbuffer`（Wayland `wl_shm` / X11 MIT-SHM）へ直接描画することで、
//! UIプロセスのメモリ使用量をGPU描画比で1/10以下へ削減する。

use egui::epaint::{Color32, ColorImage, ImageData, Mesh, Primitive, TextureId, Vertex};
use egui::{ClippedPrimitive, TextureFilter, TexturesDelta};
use std::collections::HashMap;
use std::sync::Arc;

struct SwTexture {
	image: Arc<ColorImage>,
	linear: bool,
}

impl SwTexture {
	#[inline(always)]
	fn width(&self) -> usize {
		self.image.size[0]
	}

	#[inline(always)]
	fn height(&self) -> usize {
		self.image.size[1]
	}

	#[inline(always)]
	fn sample_nearest(&self, u: f32, v: f32) -> [u8; 4] {
		let w = self.width();
		let h = self.height();
		if w == 0 || h == 0 {
			return [255, 255, 255, 255];
		}
		let x = ((u * w as f32).floor() as isize).clamp(0, w as isize - 1) as usize;
		let y = ((v * h as f32).floor() as isize).clamp(0, h as isize - 1) as usize;
		self.image.pixels[y * w + x].to_array()
	}

	#[inline(always)]
	fn sample_bilinear(&self, u: f32, v: f32) -> [u8; 4] {
		let w = self.width();
		let h = self.height();
		if w == 0 || h == 0 {
			return [255, 255, 255, 255];
		}
		let fx = (u * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
		let fy = (v * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
		let x0 = fx.floor() as usize;
		let y0 = fy.floor() as usize;
		let x1 = (x0 + 1).min(w - 1);
		let y1 = (y0 + 1).min(h - 1);
		let wx = ((fx - x0 as f32) * 256.0) as u32;
		let wy = ((fy - y0 as f32) * 256.0) as u32;
		let iwx = 256 - wx;
		let iwy = 256 - wy;

		let p00 = self.image.pixels[y0 * w + x0].to_array();
		let p10 = self.image.pixels[y0 * w + x1].to_array();
		let p01 = self.image.pixels[y1 * w + x0].to_array();
		let p11 = self.image.pixels[y1 * w + x1].to_array();

		let w00 = iwx * iwy;
		let w10 = wx * iwy;
		let w01 = iwx * wy;
		let w11 = wx * wy;

		let mix = |i: usize| -> u8 {
			((p00[i] as u32 * w00
				+ p10[i] as u32 * w10
				+ p01[i] as u32 * w01
				+ p11[i] as u32 * w11
				+ 32768)
				>> 16) as u8
		};
		[mix(0), mix(1), mix(2), mix(3)]
	}

	#[inline(always)]
	fn sample(&self, u: f32, v: f32) -> [u8; 4] {
		if self.linear {
			self.sample_bilinear(u, v)
		} else {
			self.sample_nearest(u, v)
		}
	}
}

#[derive(Default)]
pub struct SwRenderer {
	textures: HashMap<TextureId, SwTexture>,
}

impl SwRenderer {
	pub fn new() -> Self {
		Self::default()
	}

	/// `egui` のテクスチャ差分を反映し、`delta.set` を消費する。全置換時は `Arc<ColorImage>` をコピーせず共有する。
	pub fn update_textures(&mut self, delta: &mut TexturesDelta) {
		for (id, deltas) in delta.set.drain() {
			for image_delta in deltas {
				let ImageData::Color(src) = image_delta.image;
				let linear = image_delta.options.magnification == TextureFilter::Linear
					|| image_delta.options.minification == TextureFilter::Linear;
				if let Some([px, py]) = image_delta.pos {
					if let Some(existing) = self.textures.get_mut(&id) {
						let dst = Arc::make_mut(&mut existing.image);
						let dst_w = dst.size[0];
						let dst_h = dst.size[1];
						let src_w = src.size[0];
						let src_h = src.size[1];
						for y in 0..src_h {
							let dy = py + y;
							if dy >= dst_h {
								break;
							}
							let copy_w = src_w.min(dst_w.saturating_sub(px));
							let src_off = y * src_w;
							let dst_off = dy * dst_w + px;
							dst.pixels[dst_off..dst_off + copy_w]
								.copy_from_slice(&src.pixels[src_off..src_off + copy_w]);
						}
						existing.linear = linear;
					}
				} else {
					self.textures.insert(id, SwTexture { image: src, linear });
				}
			}
		}
	}

	/// フレーム描画後に不要テクスチャを解放し、`delta.free` を消費する。
	pub fn free_textures(&mut self, delta: &mut TexturesDelta) {
		for id in delta.free.drain() {
			self.textures.remove(&id);
		}
	}

	/// `ClippedPrimitive` 列を XRGB8888 (`0x00RRGGBB`) バッファへ描画する。
	pub fn paint(
		&self,
		fb: &mut [u32],
		width: usize,
		height: usize,
		ppp: f32,
		clear: Color32,
		primitives: &[ClippedPrimitive],
	) {
		if width == 0 || height == 0 || fb.len() < width * height {
			return;
		}
		fb[..width * height].fill(pack_rgb(clear.r(), clear.g(), clear.b()));

		for ClippedPrimitive {
			clip_rect,
			primitive,
		} in primitives
		{
			let cx0 = (clip_rect.min.x * ppp).floor().max(0.0) as usize;
			let cy0 = (clip_rect.min.y * ppp).floor().max(0.0) as usize;
			let cx1 = (clip_rect.max.x * ppp).ceil().min(width as f32).max(0.0) as usize;
			let cy1 = (clip_rect.max.y * ppp).ceil().min(height as f32).max(0.0) as usize;
			if cx0 >= cx1 || cy0 >= cy1 {
				continue;
			}
			let clip = ClipRect {
				x0: cx0,
				y0: cy0,
				x1: cx1,
				y1: cy1,
			};
			if let Primitive::Mesh(mesh) = primitive {
				self.paint_mesh(fb, width, ppp, clip, mesh);
			}
		}
	}

	fn paint_mesh(&self, fb: &mut [u32], stride: usize, ppp: f32, clip: ClipRect, mesh: &Mesh) {
		let tex = self.textures.get(&mesh.texture_id);
		let verts = &mesh.vertices;
		let indices = &mesh.indices;
		let mut i = 0;
		while i + 2 < indices.len() {
			if i + 5 < indices.len()
				&& let Some(quad) = detect_axis_aligned_quad(verts, &indices[i..i + 6])
			{
				paint_quad(fb, stride, ppp, clip, quad, tex);
				i += 6;
				continue;
			}
			let i0 = indices[i] as usize;
			let i1 = indices[i + 1] as usize;
			let i2 = indices[i + 2] as usize;
			if i0 < verts.len() && i1 < verts.len() && i2 < verts.len() {
				paint_triangle(fb, stride, ppp, clip, verts[i0], verts[i1], verts[i2], tex);
			}
			i += 3;
		}
	}
}

#[derive(Clone, Copy)]
struct ClipRect {
	x0: usize,
	y0: usize,
	x1: usize,
	y1: usize,
}

#[derive(Clone, Copy)]
struct AlignedQuad {
	x0: f32,
	y0: f32,
	x1: f32,
	y1: f32,
	u0: f32,
	v0: f32,
	u1: f32,
	v1: f32,
	color: [u8; 4],
}

/// 連続する2三角形(6インデックス)が単色の軸平行矩形（パネル・文字グリフ・サムネイル等）か判定する。
fn detect_axis_aligned_quad(verts: &[Vertex], idx: &[u32]) -> Option<AlignedQuad> {
	let mut uniq = [0usize; 4];
	let mut n = 0usize;
	for &raw in idx {
		let v = raw as usize;
		if v >= verts.len() {
			return None;
		}
		if !uniq[..n].contains(&v) {
			if n == 4 {
				return None;
			}
			uniq[n] = v;
			n += 1;
		}
	}
	if n != 4 {
		return None;
	}
	let v = [
		verts[uniq[0]],
		verts[uniq[1]],
		verts[uniq[2]],
		verts[uniq[3]],
	];
	let color = v[0].color;
	if v[1].color != color || v[2].color != color || v[3].color != color {
		return None;
	}
	let x0 = v[0].pos.x.min(v[1].pos.x).min(v[2].pos.x).min(v[3].pos.x);
	let x1 = v[0].pos.x.max(v[1].pos.x).max(v[2].pos.x).max(v[3].pos.x);
	let y0 = v[0].pos.y.min(v[1].pos.y).min(v[2].pos.y).min(v[3].pos.y);
	let y1 = v[0].pos.y.max(v[1].pos.y).max(v[2].pos.y).max(v[3].pos.y);
	if x1 <= x0 || y1 <= y0 {
		return None;
	}
	// 各頂点が正確に4隅(TL, TR, BL, BR)に対応することを確認
	let mut tl = None;
	let mut tr = None;
	let mut bl = None;
	let mut br = None;
	for vert in v {
		let left = (vert.pos.x - x0).abs() < 1e-4;
		let right = (vert.pos.x - x1).abs() < 1e-4;
		let top = (vert.pos.y - y0).abs() < 1e-4;
		let bottom = (vert.pos.y - y1).abs() < 1e-4;
		match (left, right, top, bottom) {
			(true, false, true, false) => tl = Some(vert),
			(false, true, true, false) => tr = Some(vert),
			(true, false, false, true) => bl = Some(vert),
			(false, true, false, true) => br = Some(vert),
			_ => return None,
		}
	}
	let (tl, tr, bl, br) = (tl?, tr?, bl?, br?);
	// UVも軸平行（回転・反転なし）であることを確認
	if (tl.uv.x - bl.uv.x).abs() > 1e-5
		|| (tr.uv.x - br.uv.x).abs() > 1e-5
		|| (tl.uv.y - tr.uv.y).abs() > 1e-5
		|| (bl.uv.y - br.uv.y).abs() > 1e-5
	{
		return None;
	}
	Some(AlignedQuad {
		x0,
		y0,
		x1,
		y1,
		u0: tl.uv.x,
		v0: tl.uv.y,
		u1: br.uv.x,
		v1: br.uv.y,
		color: color.to_array(),
	})
}

fn paint_quad(
	fb: &mut [u32],
	stride: usize,
	ppp: f32,
	clip: ClipRect,
	q: AlignedQuad,
	tex: Option<&SwTexture>,
) {
	let px0 = q.x0 * ppp;
	let py0 = q.y0 * ppp;
	let px1 = q.x1 * ppp;
	let py1 = q.y1 * ppp;

	let ix0 = (px0 + 0.5).floor().max(clip.x0 as f32) as usize;
	let iy0 = (py0 + 0.5).floor().max(clip.y0 as f32) as usize;
	let ix1 = (px1 + 0.5).floor().min(clip.x1 as f32).max(0.0) as usize;
	let iy1 = (py1 + 0.5).floor().min(clip.y1 as f32).max(0.0) as usize;
	if ix0 >= ix1 || iy0 >= iy1 {
		return;
	}

	// 高速経路1: 単色矩形（UVが定数＝WHITE_UV等）
	let uniform_uv = (q.u0 - q.u1).abs() < 1e-6 && (q.v0 - q.v1).abs() < 1e-6;
	if uniform_uv || tex.is_none() {
		let src = if let Some(t) = tex {
			mul_rgba(q.color, t.sample_nearest(q.u0, q.v0))
		} else {
			q.color
		};
		if src[3] == 0 {
			return;
		}
		if src[3] == 255 {
			let packed = pack_rgb(src[0], src[1], src[2]);
			for y in iy0..iy1 {
				let row = y * stride;
				fb[row + ix0..row + ix1].fill(packed);
			}
		} else {
			for y in iy0..iy1 {
				let row = &mut fb[y * stride + ix0..y * stride + ix1];
				for dst in row.iter_mut() {
					*dst = blend_over(*dst, src);
				}
			}
		}
		return;
	}

	let tex = tex.unwrap();
	let tw = tex.width();
	let th = tex.height();
	if tw == 0 || th == 0 {
		return;
	}

	let inv_w = 1.0 / (px1 - px0);
	let inv_h = 1.0 / (py1 - py0);
	let du_dx = (q.u1 - q.u0) * inv_w;
	let dv_dy = (q.v1 - q.v0) * inv_h;

	// 高速経路2: 1:1等倍テクスチャ（フォントグリフ描画の99%）
	let is_1to1 = (du_dx * tw as f32 - 1.0).abs() < 1e-3 && (dv_dy * th as f32 - 1.0).abs() < 1e-3;
	if is_1to1 {
		let base_tx = ((q.u0 + (ix0 as f32 + 0.5 - px0) * du_dx) * tw as f32).floor() as isize;
		let base_ty = ((q.v0 + (iy0 as f32 + 0.5 - py0) * dv_dy) * th as f32).floor() as isize;
		let pixels = &tex.image.pixels;
		let tint = q.color;
		for (dy, y) in (iy0..iy1).enumerate() {
			let ty = (base_ty + dy as isize).clamp(0, th as isize - 1) as usize;
			let tex_row = ty * tw;
			let fb_row = y * stride;
			for (dx, x) in (ix0..ix1).enumerate() {
				let tx = (base_tx + dx as isize).clamp(0, tw as isize - 1) as usize;
				let sample = pixels[tex_row + tx].to_array();
				if sample[3] == 0 {
					continue;
				}
				let src = mul_rgba(tint, sample);
				fb[fb_row + x] = blend_over(fb[fb_row + x], src);
			}
		}
		return;
	}

	// 高速経路3: 拡大縮小ありテクスチャ矩形（サムネイル表示等）
	let tint = q.color;
	for y in iy0..iy1 {
		let v = q.v0 + (y as f32 + 0.5 - py0) * dv_dy;
		let fb_row = y * stride;
		for x in ix0..ix1 {
			let u = q.u0 + (x as f32 + 0.5 - px0) * du_dx;
			let sample = tex.sample(u, v);
			if sample[3] == 0 {
				continue;
			}
			let src = mul_rgba(tint, sample);
			fb[fb_row + x] = blend_over(fb[fb_row + x], src);
		}
	}
}

#[allow(clippy::too_many_arguments)]
fn paint_triangle(
	fb: &mut [u32],
	stride: usize,
	ppp: f32,
	clip: ClipRect,
	v0: Vertex,
	mut v1: Vertex,
	mut v2: Vertex,
	tex: Option<&SwTexture>,
) {
	let x0 = v0.pos.x * ppp;
	let y0 = v0.pos.y * ppp;
	let mut x1 = v1.pos.x * ppp;
	let mut y1 = v1.pos.y * ppp;
	let mut x2 = v2.pos.x * ppp;
	let mut y2 = v2.pos.y * ppp;

	let mut area = edge(x0, y0, x1, y1, x2, y2);
	if area.abs() < 1e-6 {
		return;
	}
	if area < 0.0 {
		std::mem::swap(&mut v1, &mut v2);
		std::mem::swap(&mut x1, &mut x2);
		std::mem::swap(&mut y1, &mut y2);
		area = -area;
	}

	let min_x = x0.min(x1).min(x2).floor().max(clip.x0 as f32) as usize;
	let min_y = y0.min(y1).min(y2).floor().max(clip.y0 as f32) as usize;
	let max_x = x0.max(x1).max(x2).ceil().min(clip.x1 as f32).max(0.0) as usize;
	let max_y = y0.max(y1).max(y2).ceil().min(clip.y1 as f32).max(0.0) as usize;
	if min_x >= max_x || min_y >= max_y {
		return;
	}

	let inv_area = 1.0 / area;
	let c0 = v0.color.to_array();
	let c1 = v1.color.to_array();
	let c2 = v2.color.to_array();
	let uniform_color = c0 == c1 && c1 == c2;
	let uniform_uv = (v0.uv.x - v1.uv.x).abs() < 1e-6
		&& (v1.uv.x - v2.uv.x).abs() < 1e-6
		&& (v0.uv.y - v1.uv.y).abs() < 1e-6
		&& (v1.uv.y - v2.uv.y).abs() < 1e-6;
	let flat_tex = if uniform_uv {
		tex.map(|t| t.sample_nearest(v0.uv.x, v0.uv.y))
	} else {
		None
	};

	let top_left_0 = is_top_left(x1, y1, x2, y2);
	let top_left_1 = is_top_left(x2, y2, x0, y0);
	let top_left_2 = is_top_left(x0, y0, x1, y1);

	for y in min_y..max_y {
		let py = y as f32 + 0.5;
		let fb_row = y * stride;
		for x in min_x..max_x {
			let px = x as f32 + 0.5;
			let w0 = edge(x1, y1, x2, y2, px, py);
			if w0 < 0.0 || (w0 == 0.0 && !top_left_0) {
				continue;
			}
			let w1 = edge(x2, y2, x0, y0, px, py);
			if w1 < 0.0 || (w1 == 0.0 && !top_left_1) {
				continue;
			}
			let w2 = edge(x0, y0, x1, y1, px, py);
			if w2 < 0.0 || (w2 == 0.0 && !top_left_2) {
				continue;
			}

			let b0 = w0 * inv_area;
			let b1 = w1 * inv_area;
			let b2 = 1.0 - b0 - b1;

			let vc = if uniform_color {
				c0
			} else {
				[
					(c0[0] as f32 * b0 + c1[0] as f32 * b1 + c2[0] as f32 * b2 + 0.5) as u8,
					(c0[1] as f32 * b0 + c1[1] as f32 * b1 + c2[1] as f32 * b2 + 0.5) as u8,
					(c0[2] as f32 * b0 + c1[2] as f32 * b1 + c2[2] as f32 * b2 + 0.5) as u8,
					(c0[3] as f32 * b0 + c1[3] as f32 * b1 + c2[3] as f32 * b2 + 0.5) as u8,
				]
			};

			let src = if let Some(ft) = flat_tex {
				mul_rgba(vc, ft)
			} else if let Some(t) = tex {
				let u = v0.uv.x * b0 + v1.uv.x * b1 + v2.uv.x * b2;
				let v = v0.uv.y * b0 + v1.uv.y * b1 + v2.uv.y * b2;
				mul_rgba(vc, t.sample(u, v))
			} else {
				vc
			};

			if src[3] != 0 {
				fb[fb_row + x] = blend_over(fb[fb_row + x], src);
			}
		}
	}
}

#[inline(always)]
fn edge(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
	(px - ax) * (by - ay) - (py - ay) * (bx - ax)
}

#[inline(always)]
fn is_top_left(ax: f32, ay: f32, bx: f32, by: f32) -> bool {
	let dy = by - ay;
	let dx = bx - ax;
	dy > 0.0 || (dy == 0.0 && dx < 0.0)
}

#[inline(always)]
fn div255(x: u32) -> u32 {
	((x + 128) * 257) >> 16
}

#[inline(always)]
fn mul_rgba(a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
	[
		div255(a[0] as u32 * b[0] as u32) as u8,
		div255(a[1] as u32 * b[1] as u32) as u8,
		div255(a[2] as u32 * b[2] as u32) as u8,
		div255(a[3] as u32 * b[3] as u32) as u8,
	]
}

#[inline(always)]
fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
	((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// Premultiplied sRGBA を不透明 XRGB8888 バッファへ合成する。
#[inline(always)]
fn blend_over(dst: u32, src: [u8; 4]) -> u32 {
	let sa = src[3];
	if sa == 0 {
		return dst;
	}
	if sa == 255 {
		return pack_rgb(src[0], src[1], src[2]);
	}
	let inv = 255 - sa as u32;
	let dr = (dst >> 16) & 0xff;
	let dg = (dst >> 8) & 0xff;
	let db = dst & 0xff;
	let r = (src[0] as u32 + div255(dr * inv)).min(255) as u8;
	let g = (src[1] as u32 + div255(dg * inv)).min(255) as u8;
	let b = (src[2] as u32 + div255(db * inv)).min(255) as u8;
	pack_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
	use super::*;
	use egui::{Pos2, Rect, TextureOptions};

	#[test]
	fn renders_solid_and_clipped_quad() {
		let renderer = SwRenderer::new();
		let mut mesh = Mesh::default();
		mesh.add_colored_rect(
			Rect::from_min_max(Pos2::new(2.0, 2.0), Pos2::new(10.0, 10.0)),
			Color32::from_rgb(100, 150, 200),
		);
		let prim = ClippedPrimitive {
			clip_rect: Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(6.0, 6.0)),
			primitive: Primitive::Mesh(mesh),
		};
		let mut fb = vec![0u32; 16 * 16];
		renderer.paint(&mut fb, 16, 16, 1.0, Color32::BLACK, &[prim]);
		assert_eq!(fb[16 + 1], 0x0000_0000);
		assert_eq!(fb[3 * 16 + 3], pack_rgb(100, 150, 200));
		assert_eq!(fb[7 * 16 + 7], 0x0000_0000); // clipped out
	}

	#[test]
	fn renders_textured_quad_and_frees_texture() {
		let mut renderer = SwRenderer::new();
		let mut delta = TexturesDelta::default();
		let img = ColorImage::filled([2, 2], Color32::from_rgb(40, 80, 120));
		let id = TextureId::Managed(1);
		delta.push(
			id,
			egui::epaint::ImageDelta::full(img, TextureOptions::LINEAR),
		);
		renderer.update_textures(&mut delta);

		let mut mesh = Mesh::with_texture(id);
		mesh.add_rect_with_uv(
			Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(8.0, 8.0)),
			Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
			Color32::WHITE,
		);
		let prim = ClippedPrimitive {
			clip_rect: Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(8.0, 8.0)),
			primitive: Primitive::Mesh(mesh),
		};
		let mut fb = vec![0u32; 8 * 8];
		renderer.paint(&mut fb, 8, 8, 1.0, Color32::BLACK, &[prim]);
		assert_eq!(fb[4 * 8 + 4], pack_rgb(40, 80, 120));

		let mut free_delta = TexturesDelta::default();
		free_delta.free(id);
		renderer.free_textures(&mut free_delta);
		assert!(renderer.textures.is_empty());
	}
}
