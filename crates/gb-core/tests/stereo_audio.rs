use gb_core::{cartridge::Cartridge, gameboy::GameBoy};

fn setup(route: u8) -> GameBoy {
    let mut game = GameBoy::new(Cartridge::new(vec![0; 0x8000]).unwrap());
    let bus = game.get_mut_bus();
    bus.write8(0xFF26, 0);
    bus.write8(0xFF26, 0x80);
    bus.write8(0xFF24, 0x77);
    bus.write8(0xFF25, route);
    game.set_audio_sample_rate(65_536); // 64 DMG ticks per stereo sample
    game
}

fn collect(game: &mut GameBoy, count: usize) -> Vec<[f32; 2]> {
    let mut frames = Vec::new();
    while frames.len() < count {
        game.step();
        frames.extend_from_slice(game.audio_samples());
    }
    frames
}

#[test]
fn both_pulses_play_the_selected_duty_at_the_programmed_pitch() {
    for (channel, duty, expected) in [(0, 0, 0b00000001u8), (1, 2, 0b10000111u8)] {
        let mut game = setup(0x10 << channel);
        let base = 0xFF11 + 5 * channel;
        let bus = game.get_mut_bus();
        bus.write8(base, duty << 6);
        bus.write8(base + 1, 0xF0);
        bus.write8(base + 2, 0xF0);
        bus.write8(base + 3, 0x87);
        for (i, [left, right]) in collect(&mut game, 24).into_iter().enumerate() {
            let high = expected & (0x80 >> (i % 8)) != 0;
            assert_eq!(left < 0.0, high);
            assert!(left.abs() > 0.2);
            assert_eq!(right, 0.0);
        }
    }
}

#[test]
fn wave_plays_the_nibbles_in_order_on_the_right() {
    let mut game = setup(0x04);
    let bus = game.get_mut_bus();
    bus.write8(0xFF30, 0x0F);
    bus.write8(0xFF31, 0x48);
    bus.write8(0xFF1A, 0x80);
    bus.write8(0xFF1C, 0x20);
    bus.write8(0xFF1D, 0xE0);
    bus.write8(0xFF1E, 0x87);
    let pcm = collect(&mut game, 4);
    for (frame, digital) in pcm.iter().zip([0, 15, 4, 8]) {
        let ideal = (15.0 - 2.0 * digital as f32) / 60.0;
        assert_eq!(frame[0], 0.0);
        // The DMG's initial fetch delay blends the preceding nibble into the sample.
        assert!((frame[1] - ideal).abs() < 0.05, "{pcm:?}");
    }
}

#[test]
fn narrow_noise_repeats_its_127_step_pattern() {
    let mut game = setup(0x88);
    let bus = game.get_mut_bus();
    bus.write8(0xFF21, 0xF0);
    bus.write8(0xFF22, 0x0C);
    bus.write8(0xFF23, 0x80);
    let pcm = collect(&mut game, 254);
    let signs: Vec<_> = pcm
        .iter()
        .map(|&[left, right]| {
            assert_eq!(left, right);
            left < 0.0
        })
        .collect();
    assert_eq!(signs[..7], [false; 7]);
    assert_eq!(signs[7..13], [true; 6]);
    assert_eq!(signs[..127], signs[127..]);
}

#[test]
fn sample_count_tracks_emulated_cycles_at_a_fractional_rate() {
    let mut game = setup(0);
    game.set_audio_sample_rate(44_100);
    let mut cycles = 0_u64;
    let mut count = 0;
    while cycles < 419_430 {
        cycles += u64::from(game.step());
        count += game.audio_samples().len() as u64;
    }
    assert_eq!(count, cycles * 44_100 / 4_194_304);
    game.set_audio_sample_rate(0);
    for _ in 0..100 {
        game.step();
        assert!(game.audio_samples().is_empty());
    }
}
