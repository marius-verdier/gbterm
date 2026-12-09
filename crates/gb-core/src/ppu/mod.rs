use crate::ppu::{
    obj_pixel::ObjPixel,
    sprite::{Sprite, sprite_from_oam},
};
use std::collections::VecDeque;

mod obj_pixel;
mod sprite;

#[cfg(feature = "scanline-trace")]
pub mod scanline_trace;
#[cfg(feature = "scanline-trace")]
use scanline_trace::{ScanlineEvent, ScanlineSample, ScanlineTrace};

const BG_STARTUP_DOTS: u8 = 12;
const WINDOW_X_OFFSET: u8 = 7;
const LINE_END_LEAD: u16 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FetcherStep {
    Tile,
    DataLow,
    DataHigh,
    Push,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum PpuMode {
    HBlank = 0,
    VBlank = 1,
    OamScan = 2,
    Drawing = 3,
}

#[derive(Default)]
pub struct PpuTickResult {
    pub request_vblank: bool,
    pub request_stat: bool,
    pub render_scanline: bool,
}

/// Observable LCD output timing on the two DMGs photographed by Mealybug.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DmgDisplay {
    #[default]
    CpuB,
    Blob,
}

struct LcdPixel {
    x: u8,
    bg_color: u8,
    obj: Option<ObjPixel>,
    bg_enabled: bool,
    overlap_palette: Option<u8>,
}

pub struct Ppu {
    lcdc: u8,
    stat: u8,

    scy: u8,
    scx: u8,

    ly: u8,
    lyc: u8,

    bgp: u8,
    obp0: u8,
    obp1: u8,

    wy: u8,
    wx: u8,

    dot: u16,
    stat_irq_line: bool,

    display: DmgDisplay,
    lcd_pixel: Option<LcdPixel>,
    bgp_written: bool,
    emitted_since_bgp_write: bool,
    window_x_match: bool,
    previous_window_x_match: bool,
    window_disabled_at_pixel: bool,
    window_restore_strobe: bool,
    window_startup_wait: u8,
    framebuffer: [u8; 160 * 144],
    window_line: u8,
    window_y_triggered: bool,

    bg_fifo: VecDeque<u8>,

    fetcher_step: FetcherStep,
    fetcher_ticks: u8,
    fetcher_x: u8,

    fetched_tile: u8,
    fetched_low: u8,
    fetched_high: u8,

    startup_bg_phase: Option<u8>,
    fetcher_first_pass: bool,
    pixel_x: u8,
    startup_ticks: u8,
    pixels_to_discard: u8,
    fine_scroll_counter: Option<u8>,

    fetching_window: bool,

    mode3_finished: bool,

    line_sprites: Vec<Sprite>,
    next_sprite_index: usize,

    obj_disable_strobe: bool,
    obj_fetch_active: bool,
    obj_fetch_ticks: u8,
    active_sprite: Option<Sprite>,

    obj_fifo: VecDeque<Option<ObjPixel>>,

    obj_fetched_low: u8,
    obj_fetched_high: u8,

    obj_fetch_wait: u8,
    obj_penalty_tiles: u32,
    obj_penalty_window_tiles: u32,

    stat_visible_mode: PpuMode,
    ly_coincidence: bool,
    first_line_after_lcd_enable: bool,
    #[cfg(feature = "scanline-trace")]
    scanline_trace: Option<ScanlineTrace>,
}

impl Ppu {
    pub fn new() -> Self {
        Self {
            lcdc: 0,
            stat: 0,

            scy: 0,
            scx: 0,

            ly: 0,
            lyc: 0,

            bgp: 0,
            obp0: 0,
            obp1: 0,

            wy: 0,
            wx: 0,

            dot: 0,
            stat_irq_line: false,

            display: DmgDisplay::default(),
            lcd_pixel: None,
            bgp_written: false,
            emitted_since_bgp_write: false,
            window_x_match: false,
            previous_window_x_match: false,
            window_disabled_at_pixel: false,
            window_restore_strobe: false,
            window_startup_wait: 0,
            framebuffer: [0; 160 * 144],
            window_line: 0,
            window_y_triggered: false,

            bg_fifo: VecDeque::with_capacity(8),

            fetcher_step: FetcherStep::Tile,
            fetcher_ticks: 0,
            fetcher_x: 0,

            fetched_tile: 0,
            fetched_low: 0,
            fetched_high: 0,

            startup_bg_phase: None,
            fetcher_first_pass: true,
            pixel_x: 0,
            startup_ticks: 0,
            pixels_to_discard: 0,
            fine_scroll_counter: None,

            fetching_window: false,

            mode3_finished: false,

            line_sprites: Vec::with_capacity(10),
            next_sprite_index: 0,

            obj_disable_strobe: false,
            obj_fetch_active: false,
            obj_fetch_ticks: 0,
            active_sprite: None,

            obj_fifo: VecDeque::with_capacity(8),

            obj_fetched_low: 0,
            obj_fetched_high: 0,

            obj_fetch_wait: 0,

            obj_penalty_tiles: 0,
            obj_penalty_window_tiles: 0,

            stat_visible_mode: PpuMode::HBlank,
            ly_coincidence: true,
            first_line_after_lcd_enable: false,
            #[cfg(feature = "scanline-trace")]
            scanline_trace: None,
        }
    }

    pub(crate) fn after_boot(ly: u8, dot: u16, display: DmgDisplay) -> Self {
        let mut ppu = Self::new();
        ppu.display = display;
        ppu.lcdc = 0x91;
        ppu.bgp = 0xFC;
        ppu.obp0 = 0xFF;
        ppu.obp1 = 0xFF;
        ppu.ly = ly;
        ppu.dot = dot;
        ppu.stat_visible_mode = ppu.current_mode();
        ppu.update_ly_coincidence();
        ppu
    }

    fn begin_bg_pipeline(&mut self) {
        self.bg_fifo.clear();

        self.fetcher_step = FetcherStep::Tile;
        self.fetcher_ticks = 0;
        self.fetcher_x = 0;

        self.fetched_tile = 0;
        self.fetched_low = 0;
        self.fetched_high = 0;

        self.startup_bg_phase = Some(0);
        self.fetcher_first_pass = true;
        self.pixel_x = 0;
        self.window_x_match = false;
        self.previous_window_x_match = false;
        self.window_disabled_at_pixel = false;
        self.window_startup_wait = 0;
        self.startup_ticks = 0;
        self.pixels_to_discard = 0;
        self.fine_scroll_counter = Some(0);

        self.fetching_window = false;
        self.mode3_finished = false;
        self.sample_window_y();

        self.next_sprite_index = 0;

        self.obj_fetch_active = false;
        self.obj_fetch_ticks = 0;
        self.active_sprite = None;
        self.obj_fifo.clear();

        self.obj_fetched_low = 0;
        self.obj_fetched_high = 0;

        self.obj_fetch_wait = 0;
        self.obj_penalty_tiles = 0;
        self.obj_penalty_window_tiles = 0;
    }

    fn update_ly_coincidence(&mut self) {
        if self.lcd_enabled() {
            let line_transition = self.dot == 0 && (1..144).contains(&self.ly);
            self.ly_coincidence = !line_transition && self.ly_for_coincidence() == self.lyc;
        }
    }

    fn visible_line_ending(&self) -> bool {
        self.ly < 144 && self.dot >= self.scanline_length() - LINE_END_LEAD
    }

    fn read_ly(&self) -> u8 {
        // The line-end pulse advances LY and drives the Mode 2 STAT source.
        // The PPU enters the next mode half an M-cycle later.
        if self.visible_line_ending() {
            self.ly + 1
        } else {
            self.ly_for_coincidence()
        }
    }

    fn ly_for_coincidence(&self) -> u8 {
        // LY becomes zero early on the last line of VBlank.
        if self.ly == 153 && self.dot >= 4 {
            0
        } else {
            self.ly
        }
    }

    fn mode3_start_dot(&self) -> u16 {
        if self.first_line_after_lcd_enable {
            79
        } else {
            80
        }
    }

    fn take_obj_fetch_wait(&mut self, sprite: Sprite) -> u8 {
        let screen_x = i16::from(sprite.x) - 8;
        let (layer_x, considered_tile) = if self.fetching_window {
            let window_left = self.wx as i16 - 7;
            let window_x = screen_x - window_left;

            (window_x.max(0) as u8, &mut self.obj_penalty_window_tiles)
        } else {
            (
                (screen_x + i16::from(self.scx)) as u8,
                &mut self.obj_penalty_tiles,
            )
        };

        let tile_index = (layer_x / 8) as u32;
        let tile_mask = 1u32 << tile_index;

        if *considered_tile & tile_mask != 0 {
            return 0;
        }

        *considered_tile |= tile_mask;
        let position_in_tile = layer_x & 0x07;

        5u8.saturating_sub(position_in_tile)
    }

    fn tick_oam_scan(&mut self, oam: &[u8; 0xA0]) {
        debug_assert!(self.dot < 80);

        if self.dot == 0 {
            self.bgp_written = false;
            self.emitted_since_bgp_write = false;

            self.line_sprites.clear();
        }

        if self.dot.is_multiple_of(2) {
            return;
        }

        if self.line_sprites.len() == 10 {
            return;
        }

        let index = (self.dot / 2) as usize;
        let sprite = sprite_from_oam(oam, index);

        if self.sprite_visible_on_scanline(sprite, self.ly) {
            self.line_sprites.push(sprite);
        }
    }

    fn should_start_obj_fetch(&mut self) -> bool {
        if self.obj_fetch_active {
            return false;
        }

        if self.lcdc & 0x02 == 0 || self.obj_disable_strobe {
            return false;
        }

        if self.pixel_x >= 160 {
            return false;
        }

        let beam_x = if self.startup_ticks < BG_STARTUP_DOTS {
            self.startup_ticks.saturating_sub(BG_STARTUP_DOTS - 8)
        } else {
            self.pixel_x + 8
        };
        while self
            .line_sprites
            .get(self.next_sprite_index)
            .is_some_and(|sprite| sprite.x < beam_x)
        {
            self.next_sprite_index += 1;
        }
        self.line_sprites
            .get(self.next_sprite_index)
            .is_some_and(|sprite| sprite.x == beam_x)
    }

    fn start_obj_fetch(&mut self) {
        let sprite = self.line_sprites[self.next_sprite_index];
        self.next_sprite_index += 1;
        self.obj_fetch_wait = self.take_obj_fetch_wait(sprite);
        self.active_sprite = Some(sprite);
        self.obj_fetch_active = true;
        self.obj_fetch_ticks = 0;
    }

    fn tick_obj_fetch(&mut self, vram: &[u8; 0x2000]) {
        debug_assert!(self.obj_fetch_active);

        // While the sprite waits for the VRAM bus the BG fetcher completes
        // its current tile. The sprite takes the bus after its trigger dot.
        if self.startup_ticks == BG_STARTUP_DOTS
            && (self.obj_fetch_wait > 0 || self.obj_fetch_ticks == 0)
            && self.lcdc & 2 != 0
            && !self.obj_disable_strobe
        {
            self.tick_bg_fetcher(vram);
        }

        if self.obj_fetch_wait > 0 {
            self.obj_fetch_wait -= 1;
            return;
        }

        self.obj_fetch_ticks += 1;

        match self.obj_fetch_ticks {
            5 => self.obj_fetched_low = vram[self.obj_plane_address()],
            7 => {
                // The high byte arrives as the pixel clock resumes.
                self.obj_fetched_high = vram[self.obj_plane_address() + 1];
                self.merge_active_sprite_into_fifo();
                self.obj_fetch_active = false;
                self.active_sprite = None;
            }
            _ => {}
        }
    }

    fn fetch_tile_id(&self, vram: &[u8; 0x2000]) -> u8 {
        let (map_offset, tile_x, tile_y) = if self.fetching_window {
            let tile_x = self.fetcher_x as usize;
            let tile_y = (self.window_line / 8) as usize;

            (self.window_tile_map_offset(), tile_x, tile_y)
        } else {
            let bg_y = self.ly.wrapping_add(self.scy);

            let tile_x = ((self.scx / 8).wrapping_add(self.fetcher_x) & 0x1F) as usize;

            let tile_y = (bg_y / 8) as usize;

            (self.bg_tile_map_offset(), tile_x, tile_y)
        };

        vram[map_offset + tile_y * 32 + tile_x]
    }

    fn fetch_tile_row_offset(&self) -> usize {
        let row = if self.fetching_window {
            (self.window_line & 0x07) as usize
        } else {
            let bg_y = self.ly.wrapping_add(self.scy);
            (bg_y & 0x07) as usize
        };

        self.tile_data_offset(self.fetched_tile) + row * 2
    }

    fn tick_startup_bg_read(&mut self, vram: &[u8; 0x2000]) {
        let Some(phase) = self.startup_bg_phase else {
            return;
        };
        // During the eight hidden pixel clocks the VRAM bus fetches the
        // first visible tile independently of the sprite-gated shifter.
        match phase {
            4 => self.fetched_tile = self.fetch_tile_id(vram),
            6 => self.fetched_low = vram[self.fetch_tile_row_offset()],
            8 => self.fetched_high = vram[self.fetch_tile_row_offset() + 1],
            _ => {}
        }
        self.startup_bg_phase = Some(phase.saturating_add(1));
    }

    fn tick_bg_fetcher(&mut self, vram: &[u8; 0x2000]) {
        if self.fetcher_step == FetcherStep::Push {
            // BG pixels are pushed only when the FIFO is empty.
            if self.bg_fifo.is_empty() {
                for bit in (0..8).rev() {
                    let low = (self.fetched_low >> bit) & 1;

                    let high = (self.fetched_high >> bit) & 1;

                    let color_id = (high << 1) | low;

                    self.bg_fifo.push_back(color_id);
                }

                if self.fetcher_x != 0 && self.fine_scroll_counter.is_some() {
                    // A live SCX change can skip the match. Reload the fine
                    // counter on the next tile boundary.
                    self.fine_scroll_counter = Some(0);
                }
                self.startup_bg_phase = None;
                self.fetcher_x = self.fetcher_x.wrapping_add(1);

                self.fetcher_step = FetcherStep::Tile;
            }

            return;
        }

        let leaving_window = self.fetching_window
            && self.lcdc & 0x20 == 0
            && !self.window_restore_strobe
            && self.fetcher_step == FetcherStep::Tile;
        // A disable can cancel the window's first tile before the map read
        // completes. Subsequent tiles keep the index already on the VRAM bus.
        let cancel_start = leaving_window && self.fetcher_x == 0;
        if leaving_window {
            // Window disable changes the tilemap driver. Pixels already
            // in the FIFO still reach the LCD before the first background tile.
            self.fetching_window = false;
            self.window_line = self.window_line.wrapping_add(1);
            self.fetcher_x = ((usize::from(self.pixel_x) + self.bg_fifo.len()) / 8) as u8;
        }

        // Drive the VRAM address on the first dot of each two-dot read.
        // The two bitplanes have independent live LCDC and scroll inputs.
        // Window activation resets the fetch counter on the opposite clock
        // edge. Its first tile samples on the second dot of each read.
        let sample_dot = u8::from(self.fetching_window && self.fetcher_x == 0);
        if self.startup_bg_phase.is_none() && (self.fetcher_ticks == sample_dot || cancel_start) {
            match self.fetcher_step {
                FetcherStep::Tile => self.fetched_tile = self.fetch_tile_id(vram),
                FetcherStep::DataLow => self.fetched_low = vram[self.fetch_tile_row_offset()],
                FetcherStep::DataHigh => self.fetched_high = vram[self.fetch_tile_row_offset() + 1],
                FetcherStep::Push => unreachable!(),
            }
        }
        self.fetcher_ticks += 1;
        if self.fetcher_ticks < 2 {
            return;
        }
        self.fetcher_ticks = 0;
        match self.fetcher_step {
            FetcherStep::Tile => self.fetcher_step = FetcherStep::DataLow,
            FetcherStep::DataLow => self.fetcher_step = FetcherStep::DataHigh,
            FetcherStep::DataHigh => {
                // The startup pass clocks the hidden positions before the
                // shifter can load the first visible tile.
                if self.fetcher_first_pass {
                    self.fetcher_first_pass = false;
                    self.fetcher_step = FetcherStep::Tile;
                } else {
                    self.fetcher_step = FetcherStep::Push;
                }
            }

            FetcherStep::Push => unreachable!(),
        }
    }

    fn tick_bg_pipeline(&mut self, vram: &[u8; 0x2000]) -> Option<(u8, u8, Option<ObjPixel>)> {
        self.tick_startup_bg_read(vram);
        if self.obj_fetch_active {
            self.tick_obj_fetch(vram);
            if self.obj_fetch_active && self.lcdc & 2 != 0 && !self.obj_disable_strobe {
                return None;
            }
        }

        if self.should_start_window_fetch() {
            self.start_window_fetch();
        }
        // A simultaneous window hit reserves the VRAM bus until its first
        // tile is ready. The pending sprite still matches the frozen X.
        let window_read =
            self.fetching_window && self.fetcher_x == 0 && self.fetcher_step != FetcherStep::Push;
        if !window_read && self.should_start_obj_fetch() {
            self.start_obj_fetch();
            self.tick_obj_fetch(vram);
            return None;
        }

        if self.window_startup_wait > 0 {
            self.window_startup_wait -= 1;
            return None;
        }
        if self.startup_ticks < BG_STARTUP_DOTS {
            self.startup_ticks += 1;
        }

        // At the end of the startup tile fetch the fine counter compares against
        // live SCX each dot. Once it matches, later writes only affect the
        // tile address. Discarding one FIFO pixel per missed clock preserves
        // the shifter position without advancing the visible X coordinate.
        if (!self.fetcher_first_pass
            || (self.fetcher_step == FetcherStep::DataHigh && self.fetcher_ticks == 1))
            && let Some(count) = self.fine_scroll_counter
        {
            if count == self.scx & 7 {
                self.fine_scroll_counter = None;
            } else {
                self.pixels_to_discard = self.pixels_to_discard.saturating_add(1);
                self.fine_scroll_counter = Some((count + 1).min(7));
            }
        }
        // Fetcher runs first.
        self.tick_bg_fetcher(vram);

        // An armed WX match at a tile boundary delays the shifter reload by
        // one pixel. The LCD shifts out colour zero while OBJ shifts normally.
        let second_window_match = self.fetching_window && self.fetcher_x > 1;
        let window_match = self.window_y_triggered
            && self.wx == self.pixel_x + WINDOW_X_OFFSET
            && self.pixels_to_discard == 0
            && self.bg_fifo.len() == 8;
        let slip = window_match
            && (second_window_match
                || (self.lcdc & 0x20 == 0
                    && !self.fetching_window
                    && self.window_disabled_at_pixel));
        let fetched_color_id = if slip { 0 } else { self.bg_fifo.pop_front()? };

        // Fine scrolling and a window that starts off-screen discard FIFO pixels.
        if self.pixels_to_discard > 0 {
            self.pixels_to_discard -= 1;
            return None;
        }

        if self.pixel_x >= 160 {
            return None;
        }

        let x = self.pixel_x;
        let obj_pixel = self.obj_fifo.pop_front().flatten();
        // The WX comparison is captured before the next visible pixel.
        // A register write between capture and window startup preserves the hit.
        self.previous_window_x_match = self.window_x_match;
        self.window_disabled_at_pixel = self.lcdc & 0x20 == 0;
        self.window_x_match = self.pixel_x + 1 + WINDOW_X_OFFSET == self.wx;
        self.pixel_x += 1;

        Some((x, fetched_color_id, obj_pixel))
    }

    fn should_start_window_fetch(&self) -> bool {
        if self.fetching_window {
            return false;
        }

        if (self.lcdc & 0x20 == 0 && !self.window_restore_strobe)
            || self.lcdc & 0x01 == 0
            || !self.window_y_triggered
        {
            return false;
        }

        // The WX comparator sees seven positions before the first visible
        // pixel. The initial tile fetch consumes the preceding startup dots.
        if self.startup_ticks < BG_STARTUP_DOTS {
            let start = BG_STARTUP_DOTS - 8;
            self.wx < WINDOW_X_OFFSET && self.startup_ticks.checked_sub(start) == Some(self.wx)
        } else {
            self.pixels_to_discard == 0
                && if self.pixel_x == 0 {
                    self.wx == WINDOW_X_OFFSET
                } else {
                    self.window_x_match
                        || (self.window_disabled_at_pixel && self.previous_window_x_match)
                }
        }
    }

    fn start_window_fetch(&mut self) {
        // A hidden WX match reaches the fetcher on the next dot. At WX=0
        // the counter is still parked. A nonzero fine scroll holds off its
        // first clock until the match and release of the SCX gate.
        self.window_startup_wait = 0;
        if self.startup_ticks < BG_STARTUP_DOTS {
            self.window_startup_wait = 1;
            let fine_scroll = self.scx & 7;
            if self.wx == 0 && fine_scroll != 0 {
                self.window_startup_wait += fine_scroll + 1;
            }
        }
        self.startup_bg_phase = None;
        self.fetching_window = true;
        self.fine_scroll_counter = None;
        self.fetcher_first_pass = false;
        self.bg_fifo.clear();

        self.fetcher_step = FetcherStep::Tile;
        self.fetcher_ticks = 0;
        self.fetcher_x = 0;

        self.fetched_tile = 0;
        self.fetched_low = 0;
        self.fetched_high = 0;

        self.pixels_to_discard = if self.startup_ticks < BG_STARTUP_DOTS {
            WINDOW_X_OFFSET.saturating_sub(self.wx)
        } else {
            0
        };
    }

    fn sample_window_y(&mut self) {
        if self.ly < 144 && self.ly == self.wy && self.lcdc & 0x20 != 0 {
            self.window_y_triggered = true;
        }
    }

    fn current_mode(&self) -> PpuMode {
        if !self.lcd_enabled() {
            return PpuMode::HBlank;
        }

        if self.ly >= 144 {
            return PpuMode::VBlank;
        }

        if self.dot < self.mode3_start_dot() {
            if self.first_line_after_lcd_enable {
                PpuMode::HBlank
            } else {
                PpuMode::OamScan
            }
        } else if !self.mode3_finished {
            PpuMode::Drawing
        } else {
            PpuMode::HBlank
        }
    }

    fn lcd_enabled(&self) -> bool {
        self.lcdc & 0x80 != 0
    }

    fn stat_irq_signal(&self) -> bool {
        if !self.lcd_enabled() {
            return false;
        }

        let mode = self.current_mode();

        let lyc_s = self.stat & 0x40 != 0 && self.ly_coincidence;
        // The line-end pulse clocks both LY and the Mode 2 STAT source.
        let mode_2_s =
            self.stat & 0x20 != 0 && (mode == PpuMode::OamScan || self.visible_line_ending());
        let mode_1_s = self.stat & 0x10 != 0 && mode == PpuMode::VBlank;
        let mode_0_s = self.stat & 0x08 != 0 && mode == PpuMode::HBlank;

        lyc_s || mode_2_s || mode_1_s || mode_0_s
    }

    fn update_stat_irq(&mut self) -> bool {
        if !self.lcd_enabled() {
            return false;
        }
        self.update_ly_coincidence();

        let new_line = self.stat_irq_signal();

        let request_interrupt = !self.stat_irq_line && new_line;
        self.stat_irq_line = new_line;

        #[cfg(feature = "scanline-trace")]
        if request_interrupt {
            self.record_scanline_event(ScanlineEvent::StatRequest);
        }

        request_interrupt
    }

    fn bg_tile_map_offset(&self) -> usize {
        if self.lcdc & 0x08 != 0 {
            0x1C00
        } else {
            0x1800
        }
    }

    fn window_tile_map_offset(&self) -> usize {
        if self.lcdc & 0x40 != 0 {
            0x1C00
        } else {
            0x1800
        }
    }

    fn tile_data_offset(&self, tile_id: u8) -> usize {
        if self.lcdc & 0x10 != 0 {
            tile_id as usize * 16
        } else {
            let signed_id = tile_id as i8 as i16;

            (0x1000i16 + signed_id * 16) as usize
        }
    }

    fn sprite_height(&self) -> i16 {
        if self.lcdc & 0x04 != 0 { 16 } else { 8 }
    }

    pub fn read_register(&self, address: u16) -> u8 {
        match address {
            0xFF40 => self.lcdc,
            0xFF41 => {
                let coincidence = if self.ly_coincidence { 0x04 } else { 0x00 };

                0x80 | (self.stat & 0x78) | coincidence | self.stat_visible_mode as u8
            }
            0xFF42 => self.scy,
            0xFF43 => self.scx,
            0xFF44 => self.read_ly(),
            0xFF45 => self.lyc,

            0xFF47 => self.bgp,
            0xFF48 => self.obp0,
            0xFF49 => self.obp1,
            0xFF4A => self.wy,
            0xFF4B => self.wx,

            _ => unreachable!("Invalid PPU register: {address:#06X}"),
        }
    }

    pub(crate) fn begin_lcdc_write(&mut self, value: u8) {
        // The OBJ X-match gate can release the pixel clock before the
        // register write reaches the output mixer.
        self.obj_disable_strobe = value & 2 == 0;
        // CPU B can complete a captured WX match on the leading edge of
        // a window restore. The blob completes it on the register strobe.
        self.window_restore_strobe = self.display == DmgDisplay::CpuB
            && value & 0x20 != 0
            && self.lcdc & 0x20 == 0
            && self.window_x_match
            && self.window_disabled_at_pixel;
    }

    pub fn write_register(&mut self, address: u16, value: u8) -> bool {
        match address {
            0xFF40 => {
                let was_enabled = self.lcd_enabled();
                #[cfg(feature = "scanline-trace")]
                if (self.lcdc ^ value) & 1 != 0 {
                    self.record_scanline_event(ScanlineEvent::BackgroundEnable(value & 1 != 0));
                }
                if let Some(pixel) = &mut self.lcd_pixel {
                    // Before column zero the LCD has yet to sample this line.
                    // CPU B also passes a rising BG enable to the pending column.
                    if pixel.x == 0 && value & 2 == 0 {
                        pixel.obj = None;
                    }
                    if pixel.x == 0 || (self.display == DmgDisplay::CpuB && value & 1 != 0) {
                        pixel.bg_enabled = value & 1 != 0;
                    }
                }
                self.obj_disable_strobe = false;
                self.window_restore_strobe = false;
                self.lcdc = value;

                if !self.lcd_enabled() {
                    self.ly = 0;
                    self.dot = 0;
                    self.lcd_pixel = None;
                    self.bgp_written = false;
                    self.emitted_since_bgp_write = false;

                    self.window_line = 0;
                    self.window_y_triggered = false;
                    self.first_line_after_lcd_enable = false;
                } else if !was_enabled {
                    self.first_line_after_lcd_enable = true;
                    #[cfg(feature = "scanline-trace")]
                    if let Some(trace) = &mut self.scanline_trace {
                        trace.start_line(self.ly);
                    }
                }

                if was_enabled != self.lcd_enabled() {
                    self.stat_visible_mode = self.current_mode();
                }
            }
            0xFF41 => self.stat = value & 0x78,
            0xFF42 => self.scy = value,
            0xFF43 => self.scx = value,

            // Writing LY resets the scanline counter.
            0xFF44 => self.ly = 0,

            0xFF45 => self.lyc = value,

            0xFF47 => {
                if self.bgp_written
                    && self.emitted_since_bgp_write
                    && let Some(pixel) = &mut self.lcd_pixel
                {
                    pixel.overlap_palette = Some(self.bgp | value);
                }
                self.bgp_written = true;
                self.emitted_since_bgp_write = false;
                self.bgp = value;
            }
            0xFF48 => self.obp0 = value,
            0xFF49 => self.obp1 = value,
            0xFF4A => self.wy = value,
            0xFF4B => self.wx = value,

            _ => unreachable!("Invalid PPU register: {address:#06X}"),
        }

        self.update_stat_irq()
    }

    pub fn tick(&mut self, vram: &[u8; 0x2000], oam: &[u8; 0xA0]) -> PpuTickResult {
        let mut result = PpuTickResult::default();

        if !self.lcd_enabled() {
            return result;
        }

        if let Some(pixel) = self.lcd_pixel.take() {
            self.emit_lcd_pixel(pixel);
        }
        if self.dot.is_multiple_of(4) {
            self.sample_window_y();
        }
        let previous_mode = self.current_mode();
        if self.current_mode() == PpuMode::Drawing {
            if let Some((x, color_id, obj_pixel)) = self.tick_bg_pipeline(vram) {
                self.lcd_pixel = Some(LcdPixel {
                    x,
                    bg_color: color_id,
                    obj: obj_pixel.filter(|_| self.lcdc & 2 != 0),
                    bg_enabled: self.lcdc & 1 != 0,
                    overlap_palette: None,
                });
            }

            if self.pixel_x == 160 {
                self.mode3_finished = true;
                result.render_scanline = true;
            }
        }

        if self.current_mode() == PpuMode::OamScan {
            self.tick_oam_scan(oam);
        }

        self.dot += 1;

        if self.ly < 144 && self.dot == self.mode3_start_dot() {
            if self.first_line_after_lcd_enable {
                self.line_sprites.clear();
            } else {
                self.line_sprites
                    .sort_by_key(|sprite| (sprite.x, sprite.oam_index));
            }
            self.begin_bg_pipeline();
        }

        if self.dot == self.scanline_length() {
            self.dot = 0;

            self.ly += 1;

            self.first_line_after_lcd_enable = false;

            if self.ly == 144 {
                self.window_line = 0;
                self.window_y_triggered = false;
                result.request_vblank = true;
            }

            if self.ly == 154 {
                self.ly = 0;
            }
        }

        #[cfg(feature = "scanline-trace")]
        if (self.ly == 0 && self.dot == 0)
            || (self.visible_line_ending() && self.dot == self.scanline_length() - LINE_END_LEAD)
        {
            let ly = self.read_ly();
            if let Some(trace) = &mut self.scanline_trace {
                trace.start_line(ly);
            }
        }

        let new_mode = self.current_mode();
        self.stat_visible_mode = match (previous_mode, new_mode) {
            (PpuMode::HBlank, PpuMode::OamScan)
            | (PpuMode::OamScan, PpuMode::Drawing)
            | (PpuMode::Drawing, PpuMode::HBlank) => previous_mode,
            _ => new_mode,
        };

        result.request_stat = self.update_stat_irq();

        result
    }

    fn scanline_length(&self) -> u16 {
        if self.first_line_after_lcd_enable {
            452
        } else {
            456
        }
    }

    pub fn cpu_can_access_vram(&self) -> bool {
        self.cpu_can_write_vram() && self.current_mode() != PpuMode::Drawing
    }

    pub(crate) fn cpu_can_write_vram(&self) -> bool {
        self.stat_visible_mode != PpuMode::Drawing
    }

    pub fn cpu_can_access_oam(&self) -> bool {
        self.stat_visible_mode != PpuMode::Drawing
            && !matches!(self.current_mode(), PpuMode::OamScan | PpuMode::Drawing)
    }

    pub(crate) fn cpu_can_write_oam(&self) -> bool {
        self.stat_visible_mode != PpuMode::Drawing
            && !(self.stat_visible_mode == PpuMode::OamScan
                && self.current_mode() == PpuMode::OamScan)
    }

    fn emit_lcd_pixel(&mut self, pixel: LcdPixel) {
        let bg_color = if pixel.bg_enabled { pixel.bg_color } else { 0 };
        let (palette, color) = match pixel.obj {
            Some(obj) if !obj.behind_bg || bg_color == 0 => (
                if obj.use_obp1 { self.obp1 } else { self.obp0 },
                obj.color_id,
            ),
            _ => (pixel.overlap_palette.unwrap_or(self.bgp), bg_color),
        };
        self.emitted_since_bgp_write = true;
        self.set_pixel(pixel.x, self.ly, (palette >> (2 * color)) & 3);
    }

    fn set_pixel(&mut self, x: u8, y: u8, shade: u8) {
        if x >= 160 || y >= 144 {
            return;
        }

        let index = y as usize * 160 + x as usize;

        self.framebuffer[index] = shade;

        #[cfg(feature = "scanline-trace")]
        self.record_scanline_event(ScanlineEvent::Pixel { x, shade });
    }

    #[cfg(feature = "scanline-trace")]
    pub(crate) fn start_scanline_trace(&mut self, ly: u8) {
        self.scanline_trace = Some(ScanlineTrace::new(ly));
    }

    #[cfg(feature = "scanline-trace")]
    pub(crate) fn scanline_trace(&self) -> &[ScanlineSample] {
        self.scanline_trace
            .as_ref()
            .map_or(&[], ScanlineTrace::samples)
    }

    #[cfg(feature = "scanline-trace")]
    pub(crate) fn record_scanline_event(&mut self, event: ScanlineEvent) {
        let (ly, dot) = if self.visible_line_ending() {
            (self.ly + 1, self.dot as i16 - self.scanline_length() as i16)
        } else {
            (self.ly, self.dot as i16)
        };
        if self.lcd_enabled()
            && let Some(trace) = &mut self.scanline_trace
        {
            trace.record(ly, dot, event);
        }
    }

    pub fn framebuffer(&self) -> &[u8; 160 * 144] {
        &self.framebuffer
    }

    fn sprite_visible_on_scanline(&self, sprite: Sprite, ly: u8) -> bool {
        let sprite_y = sprite.y as i16 - 16;
        let line = ly as i16;
        let height = self.sprite_height();

        line >= sprite_y && line < sprite_y + height
    }

    #[cfg(test)]
    fn sprites_on_scanline(&self, oam: &[u8; 0xA0]) -> Vec<Sprite> {
        let mut sprites = Vec::with_capacity(10);

        for index in 0..40 {
            let sprite = sprite_from_oam(oam, index);

            if self.sprite_visible_on_scanline(sprite, self.ly) {
                sprites.push(sprite);

                if sprites.len() == 10 {
                    break;
                }
            }
        }

        sprites
    }

    pub(crate) fn finish_scanline(&mut self) {
        if self.ly >= 144 {
            return;
        }

        if self.fetching_window {
            self.window_line = self.window_line.wrapping_add(1);
        }
    }

    #[cfg(test)]
    fn prepare_line_sprites(&mut self, oam: &[u8; 0xA0]) {
        self.line_sprites = self.sprites_on_scanline(oam);

        self.line_sprites
            .sort_by_key(|sprite| (sprite.x, sprite.oam_index));

        self.next_sprite_index = 0;
    }

    fn obj_plane_address(&self) -> usize {
        let sprite = self.active_sprite.expect("OBJ fetch without active sprite");
        let sprite_y = sprite.y as i16 - 16;
        let height = self.sprite_height();

        let mut row = self.ly as i16 - sprite_y;

        if sprite.attributes & 0x40 != 0 {
            row = height - 1 - row;
        }

        let tile_id = if height == 16 {
            let base_tile = sprite.tile & 0xFE;

            if row < 8 { base_tile } else { base_tile + 1 }
        } else {
            sprite.tile
        };

        usize::from(tile_id) * 16 + (row & 7) as usize * 2
    }

    fn merge_active_sprite_into_fifo(&mut self) {
        let sprite = self.active_sprite.expect("OBJ fetch without active sprite");

        let sprite_left = sprite.x as i16 - 8;

        for pixel_x in 0..8i16 {
            let screen_x = sprite_left + pixel_x;

            // Pixel is outside the visible screen.
            if !(0..160).contains(&screen_x) {
                continue;
            }

            // Previous pixels have already left the pipeline.
            if screen_x < self.pixel_x as i16 {
                continue;
            }

            let bit = if sprite.attributes & 0x20 != 0 {
                pixel_x as u8
            } else {
                7 - pixel_x as u8
            };

            let low = (self.obj_fetched_low >> bit) & 1;

            let high = (self.obj_fetched_high >> bit) & 1;

            let color_id = (high << 1) | low;

            // OBJ color 0 is transparent.
            if color_id == 0 {
                continue;
            }

            let fifo_index = (screen_x - self.pixel_x as i16) as usize;

            while self.obj_fifo.len() <= fifo_index {
                self.obj_fifo.push_back(None);
            }

            // An already present pixel belongs to a
            // higher-priority OBJ and must win.
            if self.obj_fifo[fifo_index].is_none() {
                self.obj_fifo[fifo_index] = Some(ObjPixel {
                    color_id,
                    use_obp1: sprite.attributes & 0x10 != 0,
                    behind_bg: sprite.attributes & 0x80 != 0,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn ly_wraps_during_the_final_vblank_line() {
        let mut ppu = Ppu::new();

        let vram = [0u8; 0x2000];
        let oam = [0; 0xA0];
        // Enable LCD.
        ppu.write_register(0xFF40, 0x80);

        for _ in 0..(452 + 456 * 152) {
            ppu.tick(&vram, &oam);
        }

        assert_eq!(ppu.read_register(0xFF44), 153);

        for _ in 0..4 {
            ppu.tick(&vram, &oam);
        }

        assert_eq!(ppu.read_register(0xFF44), 0);
        assert_eq!(ppu.read_register(0xFF41) & 3, PpuMode::VBlank as u8);
    }

    #[test]
    fn ly_does_not_advance_when_lcd_is_disabled() {
        let mut ppu = Ppu::new();

        let vram = [0u8; 0x2000];
        let oam = [0; 0xA0];
        for _ in 0..1000 {
            ppu.tick(&vram, &oam);
        }

        assert_eq!(ppu.read_register(0xFF44), 0);
    }

    #[test]
    fn ppu_moves_through_visible_line_modes() {
        let mut ppu = Ppu::new();

        ppu.write_register(0xFF40, 0x80);

        let vram = [0u8; 0x2000];
        let oam = [0; 0xA0];
        // LCD enable starts line 0 in Mode 0.
        assert_eq!(ppu.current_mode(), PpuMode::HBlank);

        for _ in 0..78 {
            ppu.tick(&vram, &oam);
        }
        assert_eq!(ppu.current_mode(), PpuMode::HBlank);

        // The first line goes straight into drawing at dot 79.
        ppu.tick(&vram, &oam);
        assert_eq!(ppu.current_mode(), PpuMode::Drawing);

        for _ in 0..172 {
            ppu.tick(&vram, &oam);
        }

        // HBlank starts after Mode 3.
        assert_eq!(ppu.current_mode(), PpuMode::HBlank);

        for _ in 0..201 {
            ppu.tick(&vram, &oam);
        }

        // Next visible line starts in Mode 2.
        assert_eq!(ppu.read_register(0xFF44), 1);
        assert_eq!(ppu.current_mode(), PpuMode::OamScan);
    }

    #[test]
    fn ppu_requests_vblank_when_mode_1_starts() {
        let mut ppu = Ppu::new();

        let vram = [0u8; 0x2000];
        let oam = [0; 0xA0];
        ppu.write_register(0xFF40, 0x80);

        for _ in 0..(452 + 456 * 142) {
            let result = ppu.tick(&vram, &oam);
            assert!(!result.request_vblank);
        }

        assert_eq!(ppu.read_register(0xFF44), 143);

        for _ in 0..453 {
            let result = ppu.tick(&vram, &oam);
            assert!(!result.request_vblank);
        }

        assert_eq!(ppu.read_register(0xFF44), 143);
        assert!(!ppu.write_register(0xFF41, 0x20));

        for request_stat in [true, false] {
            let result = ppu.tick(&vram, &oam);
            assert!(!result.request_vblank);
            assert_eq!(result.request_stat, request_stat);
            assert_eq!(ppu.read_register(0xFF44), 144);
            assert_eq!(ppu.read_register(0xFF41) & 0b11, 0);
        }

        let result = ppu.tick(&vram, &oam);

        assert!(!result.request_stat);
        assert!(result.request_vblank);
        assert_eq!(ppu.read_register(0xFF44), 144);
        assert_eq!(ppu.read_register(0xFF41) & 0b11, 1);
    }

    #[test]
    fn signed_tile_addressing_uses_9000_as_base() {
        let mut ppu = Ppu::new();

        // LCDC bit 4 = 0: signed addressing.
        ppu.write_register(0xFF40, 0x00);

        assert_eq!(ppu.tile_data_offset(0x00), 0x1000);
        assert_eq!(ppu.tile_data_offset(0x01), 0x1010);
        assert_eq!(ppu.tile_data_offset(0xFF), 0x0FF0);
        assert_eq!(ppu.tile_data_offset(0x80), 0x0800);
    }

    #[test]
    fn bg_fifo_outputs_160_pixels_in_172_t_cycles() {
        let mut ppu = Ppu::new();
        let vram = [0u8; 0x2000];

        ppu.begin_bg_pipeline();

        let mut cycles = 0;
        let mut pixels = 0;

        while pixels < 160 {
            cycles += 1;

            if ppu.tick_bg_pipeline(&vram).is_some() {
                pixels += 1;
            }
        }

        assert_eq!(pixels, 160);
        assert_eq!(cycles, 172);
    }

    #[test]
    fn bg_fifo_scx_discard_extends_mode3() {
        let mut ppu = Ppu::new();
        let vram = [0u8; 0x2000];

        ppu.scx = 5;

        ppu.begin_bg_pipeline();

        let mut cycles = 0;
        let mut pixels = 0;

        while pixels < 160 {
            cycles += 1;

            if ppu.tick_bg_pipeline(&vram).is_some() {
                pixels += 1;
            }
        }

        assert_eq!(cycles, 177);
    }

    #[test]
    fn bg_pipeline_switches_to_window_tiles() {
        let mut ppu = Ppu::new();
        let mut vram = [0u8; 0x2000];

        // LCD + Window + Window map 9C00
        // + unsigned tile addressing + BG.
        ppu.write_register(0xFF40, 0xF1);

        ppu.write_register(0xFF4A, 0);
        ppu.write_register(0xFF4B, 47); // Window starts at x = 40.

        // BG uses tile 1.

        // Fill the entire first BG map row with tile 1.
        for tile_x in 0..32 {
            vram[0x1800 + tile_x] = 1;
        } // Window uses tile 2.
        vram[0x1C00] = 2;

        // BG tile = color 1.
        for row in 0..8 {
            vram[16 + row * 2] = 0xFF;
            vram[16 + row * 2 + 1] = 0x00;
        }

        // Window tile = color 3.
        for row in 0..8 {
            vram[32 + row * 2] = 0xFF;
            vram[32 + row * 2 + 1] = 0xFF;
        }

        ppu.begin_bg_pipeline();

        let mut output = Vec::new();

        while output.len() < 48 {
            if let Some(pixel) = ppu.tick_bg_pipeline(&vram) {
                output.push(pixel);
            }
        }

        // Before x=40: Background.
        assert_eq!(output[39].1, 1);

        // From x=40: Window.
        assert_eq!(output[40].1, 3);
    }

    #[test]
    fn clearing_window_enable_finishes_queued_window_pixels() {
        let mut vram = [0u8; 0x2000];
        let oam = [0; 0xA0];

        // The background changes from shade 1 to shade 2 at x=48.
        // The window uses shade 3.
        for row in vram[..16].chunks_exact_mut(2) {
            row[0] = 0xFF;
        }
        vram[16..32].fill(0xFF);
        for row in vram[32..48].chunks_exact_mut(2) {
            row[1] = 0xFF;
        }
        vram[0x1806..0x1820].fill(2);
        vram[0x1C00..].fill(1);

        for (after_map_read, window_end) in [(false, 48), (true, 56)] {
            // Both runs issue the disable with window pixels still queued.
            let mut line = Ppu::new();
            line.write_register(0xFF47, 0xE4);
            line.write_register(0xFF4B, 47);
            line.write_register(0xFF40, 0xF1);
            let mut disabled = false;
            let mut reenabled = false;
            for _ in 0..452 {
                line.tick(&vram, &oam);
                if !disabled
                    && line.fetching_window
                    && line.fetcher_x == 1
                    && line.fetcher_step == FetcherStep::Tile
                    && line.fetcher_ticks == u8::from(after_map_read)
                {
                    line.write_register(0xFF40, 0xD1);
                    disabled = true;
                }
                if disabled && !reenabled && line.framebuffer()[window_end] == 2 {
                    line.write_register(0xFF40, 0xF1);
                    reenabled = true;
                }
            }
            assert!(disabled && reenabled);
            assert_eq!(line.framebuffer()[..40], [1; 40]);
            assert!(
                line.framebuffer()[40..window_end]
                    .iter()
                    .all(|&shade| shade == 3)
            );
            assert!(
                line.framebuffer()[window_end..160]
                    .iter()
                    .all(|&shade| shade == 2)
            );
        }
    }

    #[test]
    fn the_left_edge_clips_the_first_window_tile() {
        let mut ppu = Ppu::new();
        let mut vram = [0u8; 0x2000];
        let oam = [0; 0xA0];
        // The first four pixels of each window tile are white, the rest black.
        vram[16..32].fill(0x0F);
        vram[0x1C00..].fill(1);
        ppu.write_register(0xFF47, 0xE4);
        ppu.write_register(0xFF4B, 3);
        ppu.write_register(0xFF40, 0xF1);
        for _ in 0..452 {
            ppu.tick(&vram, &oam);
        }
        assert_eq!(ppu.framebuffer()[..8], [3, 3, 3, 3, 0, 0, 0, 0]);
    }

    #[test]
    fn window_restart_adds_six_t_cycles_to_mode3() {
        for wx in [7, 47] {
            let mut ppu = Ppu::new();
            let vram = [0u8; 0x2000];
            ppu.write_register(0xFF40, 0xA1);
            ppu.write_register(0xFF4B, wx);
            ppu.begin_bg_pipeline();

            let mut pixels = 0;
            let cycles = (1..=200)
                .find(|_| {
                    pixels += usize::from(ppu.tick_bg_pipeline(&vram).is_some());
                    pixels == 160
                })
                .unwrap();
            assert_eq!(cycles, 178, "WX={wx}");
        }
    }

    #[test]
    fn fifo_drives_mode3_end() {
        let mut ppu = Ppu::after_boot(0, 0, DmgDisplay::CpuB);
        let vram = [0u8; 0x2000];
        let oam = [0; 0xA0];

        ppu.write_register(0xFF40, 0x80);

        // Reach dot 251.
        for _ in 0..251 {
            let result = ppu.tick(&vram, &oam);
            assert!(!result.render_scanline);
        }

        assert_eq!(ppu.dot, 251);

        assert_eq!(ppu.read_register(0xFF41) & 0b11, PpuMode::Drawing as u8,);

        // The 172nd pipeline cycle outputs pixel 160.

        let result = ppu.tick(&vram, &oam);

        assert!(result.render_scanline);
        assert_eq!(ppu.dot, 252);

        // The internal pipeline has finished.
        assert_eq!(ppu.current_mode(), PpuMode::HBlank);

        // STAT still exposes Mode 3.
        assert_eq!(ppu.read_register(0xFF41) & 0b11, PpuMode::Drawing as u8,);

        // STAT catches up on the next dot.
        ppu.tick(&vram, &oam);

        assert_eq!(ppu.dot, 253);

        assert_eq!(ppu.read_register(0xFF41) & 0b11, PpuMode::HBlank as u8,);
    }

    #[test]
    fn fifo_scx_penalty_delays_real_hblank() {
        let mut ppu = Ppu::after_boot(0, 0, DmgDisplay::CpuB);
        let vram = [0u8; 0x2000];
        let oam = [0; 0xA0];

        ppu.write_register(0xFF40, 0x80);
        ppu.write_register(0xFF43, 5);

        // 80 dots Mode 2 + 176 pipeline T-cycles.
        for _ in 0..256 {
            let result = ppu.tick(&vram, &oam);
            assert!(!result.render_scanline);
        }

        assert_eq!(ppu.read_register(0xFF41) & 0b11, PpuMode::Drawing as u8,);

        // Pipeline cycle 177.
        let result = ppu.tick(&vram, &oam);

        assert!(result.render_scanline);

        assert_eq!(ppu.dot, 257);
        assert_eq!(ppu.current_mode(), PpuMode::HBlank);
        assert_eq!(ppu.read_register(0xFF41) & 0b11, PpuMode::Drawing as u8,);

        ppu.tick(&vram, &oam);
        assert_eq!(ppu.dot, 258);
        assert_eq!(ppu.current_mode(), PpuMode::HBlank);
        assert_eq!(ppu.read_register(0xFF41) & 0b11, PpuMode::HBlank as u8,);
    }

    #[test]
    fn caches_visible_sprites_when_mode3_starts() {
        let mut ppu = Ppu::after_boot(0, 0, DmgDisplay::CpuB);
        let vram = [0u8; 0x2000];
        let mut oam = [0u8; 0xA0];

        // Enable LCD and OBJ.
        ppu.write_register(0xFF40, 0x82);

        // Sprite 0 is visible on LY 0.
        oam[0] = 16;
        oam[1] = 20;
        oam[2] = 1;

        // Sprite 1 starts at screen Y = 20,
        // so it is not visible on LY 0.
        oam[4] = 36;
        oam[5] = 30;
        oam[6] = 2;

        // Reach the start of Mode 3.
        for _ in 0..80 {
            ppu.tick(&vram, &oam);
        }

        assert_eq!(ppu.line_sprites.len(), 1);
        assert_eq!(ppu.line_sprites[0].tile, 1);
    }

    #[test]
    fn mode3_cache_contains_at_most_ten_sprites() {
        let mut ppu = Ppu::after_boot(0, 0, DmgDisplay::CpuB);
        let vram = [0u8; 0x2000];
        let mut oam = [0u8; 0xA0];

        ppu.write_register(0xFF40, 0x82);

        for index in 0..12 {
            let base = index * 4;

            // All sprites intersect LY 0.
            oam[base] = 16;
            oam[base + 1] = 8 + index as u8;
            oam[base + 2] = index as u8;
        }

        for _ in 0..80 {
            ppu.tick(&vram, &oam);
        }

        assert_eq!(ppu.line_sprites.len(), 10);
    }

    #[test]
    fn obj_fifo_renders_sprite_pixel() {
        let mut ppu = Ppu::after_boot(0, 0, DmgDisplay::CpuB);
        let mut vram = [0u8; 0x2000];
        let mut oam = [0u8; 0xA0];

        // LCD + unsigned BG + OBJ + BG.
        ppu.write_register(0xFF40, 0x93);

        ppu.write_register(0xFF47, 0xE4);
        ppu.write_register(0xFF48, 0xE4);

        // Sprite at screen (40, 0).
        oam[0] = 16;
        oam[1] = 48;
        oam[2] = 1;
        oam[3] = 0;

        // First sprite pixel = color 3.
        vram[16] = 0x80;
        vram[17] = 0x80;

        while !ppu.mode3_finished {
            ppu.tick(&vram, &oam);
        }

        assert_eq!(ppu.framebuffer()[40], 3);

        // Second OBJ pixel is transparent,
        // so background remains color 0.
        assert_eq!(ppu.framebuffer()[41], 0);
    }

    #[test]
    fn obj_fifo_respects_bg_priority() {
        let mut ppu = Ppu::after_boot(0, 0, DmgDisplay::CpuB);
        let mut vram = [0u8; 0x2000];
        let mut oam = [0u8; 0xA0];

        // LCD + unsigned BG + OBJ + BG.
        ppu.write_register(0xFF40, 0x93);

        ppu.write_register(0xFF47, 0xE4);
        ppu.write_register(0xFF48, 0xE4);

        // Fill BG map with tile 1.
        for tile_x in 0..32 {
            vram[0x1800 + tile_x] = 1;
        }

        // BG tile 1:
        // x=40 -> color 1
        // x=41 -> color 0
        //
        // Since 40 % 8 = 0, these are the first two
        // pixels of a tile.
        vram[16] = 0b1000_0000;
        vram[17] = 0;

        // Sprite starts at x=40.
        oam[0] = 16;
        oam[1] = 48;
        oam[2] = 2;

        // Behind BG.
        oam[3] = 0x80;

        // Sprite tile 2:
        // first two pixels = color 3.
        vram[32] = 0b1100_0000;
        vram[33] = 0b1100_0000;

        while !ppu.mode3_finished {
            ppu.tick(&vram, &oam);
        }

        // BG color 1 hides the OBJ.
        assert_eq!(ppu.framebuffer()[40], 1);

        // BG color 0 does NOT hide the OBJ.
        assert_eq!(ppu.framebuffer()[41], 3);
    }

    fn mode3_cycles_with_one_sprite_at(screen_x: u8) -> u16 {
        let mut ppu = Ppu::new();
        let vram = [0u8; 0x2000];
        let mut oam = [0u8; 0xA0];

        // LCD + OBJ + BG.
        ppu.write_register(0xFF40, 0x83);

        // Sprite visible on LY 0.
        oam[0] = 16;
        oam[1] = screen_x + 8;
        oam[2] = 1;
        oam[3] = 0;

        ppu.prepare_line_sprites(&oam);
        ppu.begin_bg_pipeline();

        let mut cycles = 0u16;

        while ppu.pixel_x < 160 {
            cycles += 1;

            ppu.tick_bg_pipeline(&vram);

            assert!(cycles < 400, "Mode 3 pipeline did not finish");
        }

        cycles
    }

    #[test]
    fn obj_penalty_depends_on_bg_tile_alignment() {
        let expected = [
            // screen x, OBJ penalty
            (0, 11),
            (1, 10),
            (2, 9),
            (3, 8),
            (4, 7),
            (5, 6),
            (6, 6),
            (7, 6),
        ];

        for (screen_x, penalty) in expected {
            let cycles = mode3_cycles_with_one_sprite_at(screen_x);

            assert_eq!(
                cycles,
                172 + penalty,
                "Unexpected OBJ penalty at screen x={screen_x}"
            );
        }
    }

    #[test]
    fn second_obj_on_same_bg_tile_only_pays_six_dots() {
        let mut ppu = Ppu::new();
        let vram = [0u8; 0x2000];
        let mut oam = [0u8; 0xA0];

        // LCD + OBJ + BG.
        ppu.write_register(0xFF40, 0x83);

        // Sprite 0 starts at screen x = 0.
        oam[0] = 16;
        oam[1] = 8;
        oam[2] = 1;

        // Sprite 1 starts at screen x = 3.
        // Both left edges are inside BG tile 0.
        oam[4] = 16;
        oam[5] = 11;
        oam[6] = 2;

        ppu.prepare_line_sprites(&oam);
        ppu.begin_bg_pipeline();

        let mut cycles = 0;

        while ppu.pixel_x < 160 {
            cycles += 1;
            ppu.tick_bg_pipeline(&vram);
        }

        // Base Mode 3       = 172
        // First OBJ at x=0  = +11
        // Second same tile  = +6
        assert_eq!(cycles, 189);
    }

    #[test]
    fn obj_penalty_uses_window_tile_alignment() {
        let mut ppu = Ppu::new();
        let vram = [0u8; 0x2000];
        let mut oam = [0u8; 0xA0];

        // LCD + Window + OBJ + BG.
        ppu.write_register(0xFF40, 0xA3);

        // Window starts at screen x = 19.
        ppu.write_register(0xFF4A, 0);
        ppu.write_register(0xFF4B, 26);

        // Sprite starts at screen x = 24.
        oam[0] = 16;
        oam[1] = 32;
        oam[2] = 1;

        ppu.prepare_line_sprites(&oam);
        ppu.begin_bg_pipeline();

        let mut cycles = 0;

        while ppu.pixel_x < 160 {
            cycles += 1;
            ppu.tick_bg_pipeline(&vram);

            assert!(cycles < 400);
        }

        // Base Mode 3    = 172
        // Window restart =   6
        // OBJ fetch      =   6
        // Alignment wait =   0
        assert_eq!(cycles, 184);
    }

    #[test]
    fn bg_and_window_have_independent_obj_penalties() {
        let mut ppu = Ppu::new();
        let vram = [0u8; 0x2000];
        let mut oam = [0u8; 0xA0];

        ppu.write_register(0xFF40, 0xA3);
        ppu.write_register(0xFF4A, 0);
        ppu.write_register(0xFF4B, 26);

        // First OBJ: BG tile 0, position 0.
        oam[0] = 16;
        oam[1] = 8;
        oam[2] = 1;

        // Second OBJ: Window tile 0, position 1.
        oam[4] = 16;
        oam[5] = 28;
        oam[6] = 2;

        ppu.prepare_line_sprites(&oam);
        ppu.begin_bg_pipeline();

        let mut cycles = 0;

        while ppu.pixel_x < 160 {
            cycles += 1;
            ppu.tick_bg_pipeline(&vram);

            assert!(cycles < 400);
        }

        // Base Mode 3    = 172
        // First OBJ      =  11
        // Window restart =   6
        // Second OBJ     =  10
        assert_eq!(cycles, 199);
    }

    #[test]
    fn oam_scan_selects_one_entry_every_two_dots() {
        let mut ppu = Ppu::after_boot(0, 0, DmgDisplay::CpuB);
        let vram = [0u8; 0x2000];
        let mut oam = [0u8; 0xA0];

        ppu.write_register(0xFF40, 0x93);

        // OAM entry 0.
        oam[0] = 16;
        oam[1] = 20;
        oam[2] = 1;

        // OAM entry 1.
        oam[4] = 16;
        oam[5] = 30;
        oam[6] = 2;

        // First dot: no completed OAM entry.
        ppu.tick(&vram, &oam);
        assert_eq!(ppu.line_sprites.len(), 0);

        // Second dot: first entry selected.
        ppu.tick(&vram, &oam);
        assert_eq!(ppu.line_sprites.len(), 1);

        // Third dot: second entry not completed.
        ppu.tick(&vram, &oam);
        assert_eq!(ppu.line_sprites.len(), 1);

        // Fourth dot: second entry selected.
        ppu.tick(&vram, &oam);
        assert_eq!(ppu.line_sprites.len(), 2);
    }

    #[test]
    fn oam_scan_does_not_read_future_entries() {
        let mut ppu = Ppu::after_boot(0, 0, DmgDisplay::CpuB);
        let vram = [0u8; 0x2000];
        let mut oam = [0u8; 0xA0];

        ppu.write_register(0xFF40, 0x93);

        // Entry 0 is visible.
        oam[0] = 16;
        oam[1] = 20;

        for _ in 0..2 {
            ppu.tick(&vram, &oam);
        }

        assert_eq!(ppu.line_sprites.len(), 1);

        // Modify entry 1 before the PPU scans it.
        oam[4] = 16;
        oam[5] = 30;

        for _ in 0..2 {
            ppu.tick(&vram, &oam);
        }

        assert_eq!(ppu.line_sprites.len(), 2);
    }
}
