use gbterm::{Framebuffer, SCREEN_HEIGHT, SCREEN_WIDTH, dmg_luminance};

pub(crate) fn draw(target: &mut [u32], width: usize, height: usize, frame: &Framebuffer) {
    target.fill(0);
    let scale = (width / SCREEN_WIDTH).min(height / SCREEN_HEIGHT);
    if scale == 0 {
        return;
    }
    let game_width = SCREEN_WIDTH * scale;
    let left = (width - game_width) / 2;
    let top = (height - SCREEN_HEIGHT * scale) / 2;
    for (row, source) in frame.chunks_exact(SCREEN_WIDTH).enumerate() {
        let start = (top + row * scale) * width + left;
        let end = start + game_width;
        for (shade, output) in source
            .iter()
            .zip(target[start..end].chunks_exact_mut(scale))
        {
            let gray = u32::from(dmg_luminance(*shade));
            output.fill(gray * 0x010101);
        }
        for repeat in 1..scale {
            target.copy_within(start..end, start + repeat * width);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_pixels_remain_exact_at_one_two_and_three_times_scale() {
        let mut frame = [0; SCREEN_WIDTH * SCREEN_HEIGHT];
        frame[1] = 1;
        frame[SCREEN_WIDTH] = 2;
        frame[SCREEN_WIDTH + 1] = 3;
        for scale in 1..=3 {
            let width = SCREEN_WIDTH * scale + 8;
            let height = SCREEN_HEIGHT * scale + 6;
            let mut output = vec![u32::MAX; width * height];
            draw(&mut output, width, height, &frame);
            assert!(output[..width * 3].iter().all(|&pixel| pixel == 0));
            for y in 0..2 * scale {
                let start = (y + 3) * width;
                assert_eq!(&output[start..start + 4], &[0; 4]);
                let (first, second) = if y < scale {
                    (0xffffff, 0xaaaaaa)
                } else {
                    (0x555555, 0)
                };
                assert!(
                    output[start + 4..start + 4 + scale]
                        .iter()
                        .all(|&p| p == first)
                );
                assert!(
                    output[start + 4 + scale..start + 4 + 2 * scale]
                        .iter()
                        .all(|&p| p == second)
                );
            }
            assert_eq!(output[(height - 4) * width + width - 5], 0xffffff);
            assert_eq!(output[(height - 4) * width + width - 4], 0);
        }
    }
}
