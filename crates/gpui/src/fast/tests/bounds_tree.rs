//! Differential ordering checks and an isolated, headless insertion benchmark.

use crate::{Bounds, Point, Size, bounds_tree::BoundsTree};
use std::{hint::black_box, time::Instant};

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<f32> {
    Bounds {
        origin: Point { x, y },
        size: Size { width, height },
    }
}

fn rows() -> Vec<Bounds<f32>> {
    let mut result = Vec::new();
    for row in 0..256 {
        let y = row as f32 * 24.;
        result.push(rect(0., y, 600., 24.));
        for cell in 0..7 {
            result.push(rect(8. + cell as f32 * 80., y + 3., 64., 18.));
        }
    }
    result
}

fn check_frame(tree: &mut BoundsTree<f32>, frame: &[Bounds<f32>]) {
    tree.clear();
    let mut reference: Vec<(Bounds<f32>, u32)> = Vec::new();
    for (index, bounds) in frame.iter().enumerate() {
        let expected = reference
            .iter()
            .filter(|(prior, _)| prior.intersects(bounds))
            .map(|(_, order)| *order)
            .max()
            .unwrap_or(0)
            + 1;
        assert_eq!(
            tree.insert(*bounds),
            expected,
            "insertion {index}: {bounds:?}"
        );
        reference.push((*bounds, expected));
    }
}

#[test]
fn bounds_insertion_differential_frames_and_degenerate_edges() {
    let mut tree = BoundsTree::default();
    let mut frame = rows();
    // Touching, zero-size, reversed extents, negative and fractional coordinates
    // must continue using the exact Bounds::intersects predicate.
    frame.extend([
        rect(0., 0., 8., 3.),
        rect(8., 3., 0., 18.),
        rect(8., 3., 64., 0.),
        rect(8., 3., -4., 18.),
        rect(-0.5, -0.5, 1., 1.),
        rect(-100., -100., 50., 50.),
    ]);
    check_frame(&mut tree, &frame);
    check_frame(&mut tree, &frame);
    for index in (0..frame.len()).step_by(17) {
        frame[index].origin.x += 0.25;
        frame[index].size.width += 2.;
    }
    check_frame(&mut tree, &frame);
    frame.reverse();
    check_frame(&mut tree, &frame);
    frame.truncate(1000);
    check_frame(&mut tree, &frame);
    check_frame(&mut tree, &[]);
    check_frame(&mut tree, &frame);
}

/// Run on the same machine/profile before and after an implementation change:
/// justrust test -p gpui --lib --profile release-fast bounds_insertion_benchmark -- --ignored --nocapture
/// Data generation and differential checking are excluded from timed regions.
#[test]
#[ignore = "isolated CPU benchmark"]
fn bounds_insertion_benchmark() {
    let frame = rows();
    let mut changed = frame.clone();
    for index in (0..changed.len()).step_by(31) {
        changed[index].origin.x += 1.;
    }
    let translated: Vec<_> = frame
        .iter()
        .map(|bounds| {
            let mut bounds = *bounds;
            bounds.origin.y += 0.25;
            bounds
        })
        .collect();
    let overlapping: Vec<_> = (0..2048)
        .map(|index| rect((index % 11) as f32, (index % 7) as f32, 800., 600.))
        .collect();
    let overlap_changed: Vec<_> = overlapping
        .iter()
        .map(|bounds| {
            let mut bounds = *bounds;
            bounds.origin.x += 0.25;
            bounds
        })
        .collect();
    for (name, first, second, cold) in [
        ("cold_rows", &frame, &frame, true),
        ("unchanged_rows", &frame, &frame, false),
        ("changed_rows", &frame, &changed, false),
        ("translated_rows", &frame, &translated, false),
        ("cold_overlap", &overlapping, &overlapping, true),
        ("changed_overlap", &overlapping, &overlap_changed, false),
    ] {
        let mut samples = Vec::new();
        let mut checksum = 0u64;
        for _ in 0..7 {
            let mut tree = BoundsTree::default();
            for bounds in first {
                black_box(tree.insert(*bounds));
            }
            let start = Instant::now();
            for iteration in 0..200 {
                if cold {
                    tree.forget();
                } else {
                    tree.clear();
                }
                let input = if iteration % 2 == 0 { second } else { first };
                for bounds in input {
                    checksum =
                        checksum.wrapping_add(black_box(tree.insert(black_box(*bounds))) as u64);
                }
            }
            samples.push(start.elapsed().as_nanos() as f64 / 200. / first.len() as f64);
        }
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "bounds-insert {name}: median {:.2} ns/insert range {:.2}..{:.2}, checksum {}",
            samples[3],
            samples[0],
            samples[6],
            black_box(checksum)
        );
    }
}
