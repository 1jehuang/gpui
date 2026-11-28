//! Differential insertion tests against both the upstream tree and a brute-force oracle.
use super::{BoundsTree, NodeKind};
use crate::{Bounds, Point, Size};
use rand::{Rng, SeedableRng};

#[allow(dead_code)]
#[path = "../../bounds_tree.rs"]
mod upstream;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<f32> {
    Bounds {
        origin: Point { x, y },
        size: Size {
            width: w,
            height: h,
        },
    }
}

fn check_frame(tree: &mut BoundsTree<f32>, frame: &[Bounds<f32>]) {
    let mut upstream = upstream::BoundsTree::default();
    let mut inserted: Vec<(Bounds<f32>, u32)> = Vec::new();
    for (index, bounds) in frame.iter().enumerate() {
        let expected = inserted
            .iter()
            .filter(|(other, _)| bounds.intersects(other))
            .map(|(_, order)| *order)
            .max()
            .unwrap_or(0)
            + 1;
        assert_eq!(upstream.insert(*bounds), expected, "upstream at {index}");
        assert_eq!(
            tree.insert(*bounds),
            expected,
            "fast at {index}: {bounds:?}"
        );
        inserted.push((*bounds, expected));
        if index % 64 == 0
            && let Some(root) = tree.root
        {
            check_node(tree, root);
        }
    }
    if let Some(root) = tree.root {
        check_node(tree, root);
    }
}

fn check_node(tree: &BoundsTree<f32>, index: usize) -> (u32, usize) {
    let node = &tree.nodes[index];
    match &node.kind {
        NodeKind::Leaf { order } => {
            assert_eq!(node.max_order, *order);
            (*order, 1)
        }
        NodeKind::Internal { children } => {
            let values: Vec<_> = children
                .as_slice()
                .iter()
                .map(|&child| check_node(tree, child))
                .collect();
            let max = values.iter().map(|(order, _)| *order).max().unwrap();
            assert_eq!(node.max_order, max);
            assert_eq!(
                values.last().unwrap().0,
                max,
                "highest child must be searched first"
            );
            assert!(values.iter().all(|(_, depth)| *depth == values[0].1));
            (max, values[0].1 + 1)
        }
    }
}

#[test]
fn insertion_matches_upstream_and_oracle_at_edges_and_splits() {
    let mut frames = vec![
        vec![
            rect(-0.0, 0.0, 10.0, 10.0),
            rect(10.0, 0.0, 10.0, 10.0),
            rect(5.0, 5.0, 0.0, 0.0),
            rect(-10.0, -10.0, 10.0, 10.0),
        ],
        vec![rect(0.25, -0.25, 1.5, 1.5); 2048],
        (0..2048)
            .map(|i| rect(0.0, i as f32 * 2.0, 10.0, 1.0))
            .collect(),
        (0..2048)
            .map(|i| rect((i % 32) as f32 * 2.0, (i / 32) as f32 * 2.0, 3.0, 3.0))
            .collect(),
    ];
    let mut rng = rand::rngs::StdRng::seed_from_u64(0xB0_0D_5);
    for _ in 0..12 {
        frames.push(
            (0..1536)
                .map(|_| {
                    rect(
                        rng.random_range(-1000..1000) as f32 * 0.25,
                        rng.random_range(-1000..1000) as f32 * 0.25,
                        rng.random_range(0..100) as f32 * 0.25,
                        rng.random_range(0..100) as f32 * 0.25,
                    )
                })
                .collect(),
        );
    }
    let mut tree = BoundsTree::default();
    for frame in frames {
        tree.forget();
        check_frame(&mut tree, &frame);
        tree.clear();
        check_frame(&mut tree, &frame);
        let translated: Vec<_> = frame
            .iter()
            .map(|b| {
                rect(
                    b.origin.x + 0.125,
                    b.origin.y - 0.25,
                    b.size.width,
                    b.size.height,
                )
            })
            .collect();
        tree.clear();
        check_frame(&mut tree, &translated);
        tree.clear();
        check_frame(&mut tree, &frame[..frame.len() / 2]);
    }
}
