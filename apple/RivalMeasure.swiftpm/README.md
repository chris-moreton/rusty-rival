# Rival measure for iPhone

The real-device measurements for NET-2205, the same as Android's `android/measure-app`.

1. On a Mac: `apple/build-xcframework.sh` (builds `apple/RustyRivalFFI.xcframework`).
2. In Xcode, open this folder (`apple/RivalMeasure.swiftpm`). Choose the iPhone as the run destination and a
   signing team under Signing & Capabilities, then Run.
3. On the iPhone, tap **Measure**, wait for `done` (well under a minute), then **Share results**.

It records:
- the first engine's construction and, at the end, a second engine's;
- the first 1 s search;
- full-strength nodes per second over 8 positions (1 s each);
- mean and maximum move time and nodes at Elo 400, 1200, 2000 and 2800;
- the process's peak physical footprint.

The results are also saved in the app's Documents folder.

For the real-device step, run it **three times** and send all three results; the middle one is quoted, since a
phone slows down as it warms. The memory figures are printed per stage: after the first engine is built, after
one full-strength search (one engine's memory), after the 8 positions (each with `newGame`, which builds a
fresh search state), and after the levels; a second engine is built only at the end. "First engine
construction" is the engine's set-up (on Android also the native library's load), not the app's start. The
level timings follow the Elo table, which is provisional until the calibration is final: run again then.
