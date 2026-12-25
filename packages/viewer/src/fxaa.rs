//! CPU reference port of Tau's viewport FXAA (`createViewportFxaa` in `fxaa.ts`, adapted from
//! pmndrs/postprocessing fxaa.frag): linear tone-mapped input, Rec.709 luminance, 0.75 subpixel
//! quality, bounded six-step search. `post.wgsl` runs the same algorithm on the GPU.

use crate::profile::fxaa as f;

/// A linear RGB image (tone-mapped, before sRGB encoding).
#[derive(Clone, Debug)]
pub struct LinearImage {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; 3]>,
}

impl LinearImage {
    pub fn new(width: usize, height: usize, pixels: Vec<[f32; 3]>) -> Self {
        assert_eq!(pixels.len(), width * height);
        Self { width, height, pixels }
    }

    fn at(&self, x: i32, y: i32) -> [f32; 3] {
        let x = x.clamp(0, self.width as i32 - 1) as usize;
        let y = y.clamp(0, self.height as i32 - 1) as usize;
        self.pixels[y * self.width + x]
    }

    /// Bilinear sample at a top-left UV with clamp-to-edge addressing (matches a linear sampler).
    fn sample(&self, uv: [f32; 2]) -> [f32; 3] {
        let px = uv[0] * self.width as f32 - 0.5;
        let py = uv[1] * self.height as f32 - 0.5;
        let x0 = px.floor() as i32;
        let y0 = py.floor() as i32;
        let fx = px - x0 as f32;
        let fy = py - y0 as f32;
        let c00 = self.at(x0, y0);
        let c10 = self.at(x0 + 1, y0);
        let c01 = self.at(x0, y0 + 1);
        let c11 = self.at(x0 + 1, y0 + 1);
        let mut out = [0.0_f32; 3];
        for channel in 0..3 {
            let top = c00[channel] + (c10[channel] - c00[channel]) * fx;
            let bottom = c01[channel] + (c11[channel] - c01[channel]) * fx;
            out[channel] = top + (bottom - top) * fy;
        }
        out
    }

    fn luminance_at(&self, uv: [f32; 2]) -> f32 {
        luminance(self.sample(uv))
    }
}

pub fn luminance(color: [f32; 3]) -> f32 {
    color[0] * f::LUMA[0] + color[1] * f::LUMA[1] + color[2] * f::LUMA[2]
}

/// Filter a linear image with Tau's viewport FXAA (six search steps).
pub fn fxaa(image: &LinearImage) -> LinearImage {
    let width = image.width;
    let height = image.height;
    let texel = [1.0 / width as f32, 1.0 / height as f32];
    let mut out = vec![[0.0_f32; 3]; width * height];
    for y in 0..height {
        for x in 0..width {
            let uv = [(x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32];
            out[y * width + x] = filter_pixel(image, uv, texel);
        }
    }
    LinearImage::new(width, height, out)
}

fn filter_pixel(image: &LinearImage, uv: [f32; 2], texel: [f32; 2]) -> [f32; 3] {
    let color = image.sample(uv);
    let center = luminance(color);
    let offset = |dx: f32, dy: f32| [uv[0] + texel[0] * dx, uv[1] + texel[1] * dy];
    let down = image.luminance_at(offset(0.0, -1.0));
    let up = image.luminance_at(offset(0.0, 1.0));
    let left = image.luminance_at(offset(-1.0, 0.0));
    let right = image.luminance_at(offset(1.0, 0.0));
    let highest = center.max(down).max(up).max(left).max(right);
    let lowest = center.min(down).min(up).min(left).min(right);
    let range = highest - lowest;
    if range < f::EDGE_THRESHOLD_MIN.max(highest * f::EDGE_THRESHOLD_SCALE) {
        return color;
    }
    let down_left = image.luminance_at(offset(-1.0, -1.0));
    let down_right = image.luminance_at(offset(1.0, -1.0));
    let up_left = image.luminance_at(offset(-1.0, 1.0));
    let up_right = image.luminance_at(offset(1.0, 1.0));
    let down_up = down + up;
    let left_right = left + right;
    let left_corners = down_left + up_left;
    let right_corners = down_right + up_right;
    let horizontal = (left_corners - left * 2.0).abs()
        + (down_up - center * 2.0).abs() * 2.0
        + (right_corners - right * 2.0).abs();
    let vertical = (up_right + up_left - up * 2.0).abs()
        + (left_right - center * 2.0).abs() * 2.0
        + (down_left + down_right - down * 2.0).abs();
    let is_horizontal = horizontal >= vertical;
    let first = if is_horizontal { down } else { left };
    let second = if is_horizontal { up } else { right };
    let gradient1 = (first - center).abs();
    let gradient2 = (second - center).abs();
    let first_steepest = gradient1 >= gradient2;
    let step = (if is_horizontal { texel[1] } else { texel[0] }) * if first_steepest { -1.0 } else { 1.0 };
    let average = (if first_steepest { first } else { second } + center) * 0.5;
    let threshold = gradient1.max(gradient2) * 0.25;
    let perpendicular = if is_horizontal { [0.0, step] } else { [step, 0.0] };
    let along = if is_horizontal { [texel[0], 0.0] } else { [0.0, texel[1]] };
    let edge_uv = [uv[0] + perpendicular[0] * 0.5, uv[1] + perpendicular[1] * 0.5];
    let mut uv1 = [edge_uv[0] - along[0], edge_uv[1] - along[1]];
    let mut uv2 = [edge_uv[0] + along[0], edge_uv[1] + along[1]];
    let mut end1 = image.luminance_at(uv1) - average;
    let mut end2 = image.luminance_at(uv2) - average;
    let mut reached1 = end1.abs() >= threshold;
    let mut reached2 = end2.abs() >= threshold;
    if !reached1 {
        uv1 = [uv1[0] - along[0], uv1[1] - along[1]];
    }
    if !reached2 {
        uv2 = [uv2[0] + along[0], uv2[1] + along[1]];
    }
    for i in 2..f::SEARCH_STEPS {
        if reached1 && reached2 {
            break;
        }
        if !reached1 {
            end1 = image.luminance_at(uv1) - average;
        }
        if !reached2 {
            end2 = image.luminance_at(uv2) - average;
        }
        reached1 = end1.abs() >= threshold;
        reached2 = end2.abs() >= threshold;
        let quality = match i {
            2 => 1.5,
            3 => 2.0,
            4 => 4.0,
            _ => 8.0,
        };
        if !reached1 {
            uv1 = [uv1[0] - along[0] * quality, uv1[1] - along[1] * quality];
        }
        if !reached2 {
            uv2 = [uv2[0] + along[0] * quality, uv2[1] + along[1] * quality];
        }
    }
    let distance1 = if is_horizontal { uv[0] - uv1[0] } else { uv[1] - uv1[1] };
    let distance2 = if is_horizontal { uv2[0] - uv[0] } else { uv2[1] - uv[1] };
    let end = if distance1 < distance2 { end1 } else { end2 };
    let correct = (end < 0.0) != (center < average);
    let edge_offset = if correct {
        0.5 - distance1.min(distance2) / (distance1 + distance2)
    } else {
        0.0
    };
    let neighborhood = (down_up + left_right) * 2.0 + left_corners + right_corners;
    let neighborhood = neighborhood / 12.0;
    let subpixel = ((neighborhood - center).abs() / range).clamp(0.0, 1.0);
    let smooth = subpixel * subpixel * (3.0 - 2.0 * subpixel);
    let offset = edge_offset.max(smooth * smooth * f::SUBPIXEL_QUALITY);
    image.sample([uv[0] + perpendicular[0] * offset, uv[1] + perpendicular[1] * offset])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luminance_uses_rec709_weights() {
        assert!((luminance([1.0, 0.0, 0.0]) - 0.2126).abs() < 1e-6);
        assert!((luminance([0.0, 1.0, 0.0]) - 0.7152).abs() < 1e-6);
        assert!((luminance([0.0, 0.0, 1.0]) - 0.0722).abs() < 1e-6);
        assert!((luminance([0.2, 0.4, 0.6]) - (0.2 * 0.2126 + 0.4 * 0.7152 + 0.6 * 0.0722)).abs() < 1e-6);
    }

    #[test]
    fn uniform_image_is_unchanged() {
        let image = LinearImage::new(8, 6, vec![[0.3, 0.4, 0.5]; 48]);
        let filtered = fxaa(&image);
        for pixel in &filtered.pixels {
            for channel in 0..3 {
                assert!((pixel[channel] - [0.3, 0.4, 0.5][channel]).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn low_contrast_noise_below_threshold_is_untouched() {
        // A 0.02 step is below the 0.0312 absolute threshold and below 12.5% of the highest value.
        let mut pixels = vec![[0.5, 0.5, 0.5]; 16];
        for y in 0..4 {
            for x in 0..4 {
                if x >= 2 {
                    pixels[y * 4 + x] = [0.52, 0.52, 0.52];
                }
            }
        }
        let image = LinearImage::new(4, 4, pixels.clone());
        let filtered = fxaa(&image);
        for (a, b) in filtered.pixels.iter().zip(&pixels) {
            for channel in 0..3 {
                assert!((a[channel] - b[channel]).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn high_contrast_edge_is_antialiased_on_the_boundary_only() {
        // Left half black, right half white: the vertical boundary should blend towards grey.
        let width = 16;
        let height = 8;
        let mut pixels = vec![[0.0_f32; 3]; width * height];
        for y in 0..height {
            for x in 0..width {
                if x >= width / 2 {
                    pixels[y * width + x] = [1.0, 1.0, 1.0];
                }
            }
        }
        let image = LinearImage::new(width, height, pixels);
        let filtered = fxaa(&image);
        let boundary = filtered.pixels[4 * width + width / 2];
        let before = filtered.pixels[4 * width + width / 2 - 1];
        assert!(boundary[0] > 0.01 && boundary[0] < 0.99, "boundary {boundary:?}");
        assert!(before[0] > 0.01 && before[0] < 0.99, "inner boundary pixel {before:?}");
        // Far from the edge the pixels stay black / white.
        let far_left = filtered.pixels[4 * width];
        let far_right = filtered.pixels[4 * width + width - 1];
        assert!(far_left[0] < 1e-4, "{far_left:?}");
        assert!(far_right[0] > 0.999, "{far_right:?}");
    }

    #[test]
    fn bilinear_sampling_matches_manual_interpolation() {
        let image = LinearImage::new(2, 2, vec![[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]]);
        let mid = image.sample([0.5, 0.5]);
        assert!((mid[0] - 0.5).abs() < 1e-6, "{mid:?}");
        let corner = image.sample([0.0, 0.0]);
        assert!((corner[0] - 0.0).abs() < 1e-6);
    }
}
