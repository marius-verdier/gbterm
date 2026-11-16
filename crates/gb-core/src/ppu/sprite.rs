#[derive(Clone, Copy, Debug)]
pub(crate) struct Sprite {
    pub(crate) oam_index: usize,
    pub(crate) x: u8,
    pub(crate) y: u8,
    pub(crate) tile: u8,
    pub(crate) attributes: u8,
}

pub(crate) fn sprite_from_oam(oam: &[u8; 0xA0], index: usize) -> Sprite {
    let base = index * 4;

    Sprite {
        oam_index: index,
        x: oam[base + 1],
        y: oam[base],
        tile: oam[base + 2],
        attributes: oam[base + 3],
    }
}

pub(crate) fn sprite_visible_on_scanline(sprite: Sprite, ly: u8) -> bool {
    let sprite_y = sprite.y as i16 - 16;
    let line = ly as i16;

    line >= sprite_y && line < sprite_y + 8
}
