# Tessera performance baseline (batch 7.1)

Measured on the local Windows x64 development machine (MSVC 14.29, OCCT 8.0.2 via cadrum
`b5cf04cd`, Rust stable) on 2026-12-25. Timings come from `cargo test -p tessera-cli --test perf --
--nocapture` (debug) and from the local release binaries built with
`cargo build --release -p tessera-desktop -p tessera-cli`.

## Headless default project (`Mounting blank`: 100 x 60 x 12 mm box)

| Measurement | Debug test binary | Release CLI (`--output part.step --stl part.stl`) |
| --- | --- | --- |
| Cold run (process start + OCCT init + evaluate + STEP + STL) | 39 ms | 99 ms (wall, includes shell start) |
| Warm run (second process) | 33 ms | not repeated |
| `--list-kernels` | 19 ms | not measured separately |
| STEP output size | 15,374 bytes | 15,374 bytes |
| Binary STL output size (12 triangles) | 684 bytes | 684 bytes |

The perf test asserts generous upper bounds (60 s for an export, 30 s for `--list-kernels`) so slow
debug runners do not flake; the printed `PERF ...` line is the regression reference.

## Release artifacts (local)

| Artifact | Size |
| --- | --- |
| `target/release/tessera-desktop.exe` | 40,952,320 bytes |
| `target/release/tessera-cli.exe` | 22,306,304 bytes |

Release smoke:

- `tessera-cli.exe --list-kernels` prints `cadrum-occt — cadrum / OCCT 8.0.2`.
- `tessera-cli.exe --output part.step --stl part.stl` writes an ISO-10303-21 STEP (15,374 bytes) and a
  684-byte binary STL (header `Tessera`, 12 triangles), reporting volume 72000.000 mm^3.
- `tessera-cli.exe --geospec smoke.json` prints `PASS box (volume 1000.000 mm^3, area 600.000 mm^2,
  6 faces, 12 edges)` and `GeoSpec smoke | 1 cases passed`.
- `tessera-desktop.exe` ran for 15 s (debug: 20 s) with the default project built at start-up, no
  panic and no wgpu validation error in stdout/stderr (killed by timeout; pixels not compared with Tau).

## Test suite (223 tests, `cargo test --workspace --offline`)

| Crate | Tests |
| --- | --- |
| `tessera-agent` | 38 |
| `tessera-cadrum` | 23 |
| `tessera-cli` | 6 (5 integration + 1 perf) |
| `tessera-desktop` | 52 |
| `tessera-geometry` | 11 |
| `tessera-project` | 9 |
| `tessera-runtime` | 15 |
| `tessera-viewer` | 69 |

## Not measured yet

- GPU frame timings (no timestamp queries / GPU profiler wired).
- Large-mesh tessellation and chunked upload throughput.
- CI runner timings (workflow not yet executed on GitHub Actions).
