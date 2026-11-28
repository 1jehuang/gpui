//! Isolated bounds insertion benchmark using the production implementation and geometry.
//! Build with `RUSTUP_TOOLCHAIN=1.98.1 justrust build -p gpui_perf --release --example bounds_tree`,
//! then execute `target/release/examples/bounds_tree` on the same machine before and after.
//! Each pass starts an empty tree, so this measures insertion, not frame replay.
use gpui_fast::{Bounds, Half, Point, Size};
use std::{hint::black_box, time::Instant};

#[allow(dead_code)]
#[path = "../../gpui/src/fast/bounds_tree.rs"]
mod bounds_tree;

fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<f32> {
    Bounds {
        origin: Point { x, y },
        size: Size {
            width: w,
            height: h,
        },
    }
}

fn main() {
    let count = 4096;
    let mut seed = 31u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let cases: Vec<(&str, Vec<_>)> = vec![
        (
            "grid",
            (0..count)
                .map(|i| bounds((i % 32) as f32 * 22.0, (i / 32) as f32 * 18.0, 20.0, 16.0))
                .collect(),
        ),
        (
            "overlap",
            (0..count)
                .map(|i| bounds((i % 32) as f32 * 8.0, (i / 32) as f32 * 6.0, 80.0, 40.0))
                .collect(),
        ),
        ("identical", vec![bounds(0.0, 0.0, 100.0, 100.0); count]),
        (
            "random",
            (0..count)
                .map(|_| {
                    bounds(
                        random() * 1600.0,
                        random() * 1000.0,
                        random() * 100.0,
                        random() * 100.0,
                    )
                })
                .collect(),
        ),
        (
            "rows",
            (0..count)
                .map(|i| bounds(0.0, i as f32 * 18.0, 800.0, 16.0))
                .collect(),
        ),
    ];
    for (name, frame) in cases {
        let mut times = Vec::new();
        let mut checksum = 0u64;
        for _ in 0..9 {
            let start = Instant::now();
            for _ in 0..30 {
                let mut tree = bounds_tree::BoundsTree::default();
                for b in &frame {
                    checksum += black_box(tree.insert(black_box(*b))) as u64;
                }
                black_box(tree);
            }
            times.push(start.elapsed().as_nanos() as f64 / (30 * count) as f64);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{name}: median {:.1} ns/insert, min {:.1}, max {:.1}, checksum {checksum}",
            times[4], times[0], times[8]
        );
    }
}
