#[derive(Clone, Copy, Debug)]
pub(crate) struct ObjPixel {
    pub(crate) color_id: u8,
    pub(crate) use_obp1: bool,
    pub(crate) behind_bg: bool,
}
