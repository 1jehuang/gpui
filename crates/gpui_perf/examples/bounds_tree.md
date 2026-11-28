# Bounds insertion benchmark

The `bounds_tree` example includes the production implementation and uses GPUI's
actual geometry types. Each timed pass constructs an empty tree, so frame replay
cannot hide insertion costs. Inputs are deterministic, with 4,096 bounds per
frame, 30 frames per sample and nine samples per process. Data generation is
outside the timed region. Tree allocation and destruction are included.

Build through hosted justrust, then execute the returned binary locally:

```sh
RUSTUP_TOOLCHAIN=1.98.1 justrust build -p gpui_perf --release --example bounds_tree
taskset -c 3 target/release/examples/bounds_tree
```

Pin both revisions to the same CPU, save each binary before rebuilding, and run
paired before/after processes. This matters on heterogeneous CPUs: unpinned runs
and changes in system load produced large timing variation during development.
The explicit installed toolchain avoids a local rustup component-install conflict
while downloading hosted artifacts. It is not a local compilation override.

## 2026-11-28: maintain max-child ordering along the insertion path

Baseline: `c2bb7f4`. Machine: Intel Core Ultra X9 388H, Linux x86_64, CPU 3.
Both revisions used the same hosted Rust 1.98.1 release build and local CPU.
Below are medians of the three process medians, in ns per insertion. All checksums
matched in every process.

| Input | Before | After | Reduction |
| --- | ---: | ---: | ---: |
| Disjoint grid | 214.8 | 209.6 | 2.4% |
| Overlapping grid | 224.6 | 219.2 | 2.4% |
| Identical bounds | 67.5 | 49.1 | 27.3% |
| Seeded random bounds | 646.5 | 640.1 | 1.0% |
| Disjoint full-width rows | 61.1 | 56.4 | 7.7% |

These are isolated insertion measurements, not a Desktop frame-time claim. The
random-case change is small. No Desktop configuration or dependency pin changed.

The optimization does not change spatial queries, bounds unions, split decisions,
replay state, or draw ordering. On a normal append the old last child is already
the old maximum. Above that node, only the insertion-path child can raise the
maximum. Splits still use the general maximum-selection code. This avoids loading
all sibling nodes to rediscover an already-known maximum.

A separate compact-node-storage experiment was rejected: although it saved space,
its extra internal-child indirection regressed simple workloads. It is not part
of the retained change.

## Correctness and repeated-frame measurements

```sh
RUSTUP_TOOLCHAIN=1.98.1 justrust test -p gpui --lib bounds_tree
RUSTUP_TOOLCHAIN=1.98.1 justrust test -p gpui --lib --profile release-fast bounds_insertion_benchmark -- --ignored --nocapture
script/check-upstream
```

The focused tests compare assigned orderings with both the upstream tree and a
brute-force overlap oracle. They cover deep splits, ties, edge touching, zero-size
and negative extents, negative/fractional coordinates, repeat frames, translation,
reordering, truncation and empty frames. Structural checks also verify balanced
leaf depth, subtree maximums and the max-last-child invariant during insertion.
The ignored benchmark additionally distinguishes unchanged, changed, translated,
and allocation-reusing cold frames.

Validation for this change: hosted `justrust check -p gpui --lib`, all 405 GPUI
library tests (3 intentionally ignored), all 10 benchmark-example tests (1
intentionally ignored), the release example build, and `script/check-upstream`
passed. The full library suite includes the incremental-versus-fresh-frame oracle.
