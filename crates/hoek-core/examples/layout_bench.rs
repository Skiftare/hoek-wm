//! Pure layout microbenchmark. Run release-mode; no native windows,
//! network, hooks, telemetry, app startup or desktop changes.
use hoek_core::{Direction, Layout, Rect, WindowId};
use std::hint::black_box;
use std::time::Instant;

const WARMUP: usize = 200;
const SAMPLES: usize = 2_000;

fn percentile(sorted: &[u128], p: usize) -> u128 {
    // Nearest rank, rather than floating-point interpolation.
    let index = (sorted.len() * p).div_ceil(100).saturating_sub(1);
    sorted[index]
}

fn run(count: u64, mixed: bool) {
    let area = Rect::new(-2560, -180, 2560, 1440);
    let mut layout = Layout::new(8, 48);
    for id in 1..=count {
        layout.add(WindowId(id));
        if mixed && id % 4 == 0 {
            layout.stack_focused(Direction::Left);
        }
    }
    let mut seed = 0xD4A3_149Fu32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        WindowId(1 + u64::from(seed) % count)
    };
    for _ in 0..WARMUP {
        layout.focus(next());
        black_box(layout.placements(area));
    }

    // Camera/packing only, separately from selection/mutation.
    let mut stable = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let start = Instant::now();
        black_box(layout.placements(area));
        stable.push(start.elapsed().as_nanos());
    }
    // Real focus jump + camera/packing path, varying target across all tiles.
    let mut focus = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let id = next();
        let start = Instant::now();
        assert!(layout.focus(black_box(id)));
        black_box(layout.placements(area));
        focus.push(start.elapsed().as_nanos());
    }
    for (name, durations) in [("stable", &mut stable), ("focus", &mut focus)] {
        durations.sort_unstable();
        println!("{count},{mixed},{name},{SAMPLES},{},{},{},{}",
            percentile(durations, 50), percentile(durations, 95),
            percentile(durations, 99), durations[SAMPLES - 1]);
    }
}

fn main() {
    println!("windows,mixed_stacks,case,samples,p50_ns,p95_ns,p99_ns,max_ns");
    for count in [1, 8, 32, 128, 512, 2048] {
        run(count, false);
        run(count, true);
    }
}
