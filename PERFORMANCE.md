# Startup performance validation

No Windows hardware/compositor measurements have been made in the headless sandbox.
There is no before/after performance table because inventing numbers would be worse
than leaving the acceptance criterion explicitly unverified.

On the target Windows 10/11 i9-10900KF / RTX 3060 Ti / 32 GB machine:

1. Build `cargo build --release -p hearth` with default features (no mock-auth).
2. Use Windows Performance Recorder and PresentMon (or an equivalent ETW trace)
   to timestamp process start and first visible present. Capture input processing
   to verify the first painted frame is also clickable.
3. Run 30 warm launches with `--trace-startup`. Collect first-frame submission
   timestamps, physical first-present timestamps, and p50/p95/max separately.
4. For cold launches, reboot or use a documented OS cache-clearing methodology.
   Record the method; do not label the second process launch 'cold'.
5. Compare empty configuration, large manifest cache, multiple accounts, locked
   keychain, unreachable network, and an absent helper. None should delay the
   first frame; those operations are deferred to a background worker.
6. Use GPUView/PresentMon during progress animation; require p95 frame time below
   16.7 ms. Confirm window-unfocused and game-running idle CPU is near zero.
7. Record executable size, Rust version, driver version, display refresh rate,
   power mode, OS build and security software with results.

The current `first_frame_submitted` trace is a useful internal diagnostic, but
cannot establish the specified warm <200 ms / cold <500 ms user-visible targets.
