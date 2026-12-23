# Rival measure for iPhone

The real-device measurements for NET-2205, the same as Android's `android/measure-app`.

1. On a Mac: `apple/build-xcframework.sh` (builds `apple/RustyRivalFFI.xcframework`).
2. In Xcode, open this folder (`apple/RivalMeasure.swiftpm`). Choose the iPhone as the run destination and a
   signing team under Signing & Capabilities, then Run.
3. On the iPhone, tap **Measure**, wait for `done` (well under a minute), then **Share results**.

It records:
- cold start (the first engine) and a second engine's construction;
- the first 1 s search;
- full-strength nodes per second over 8 positions (1 s each);
- mean and maximum move time and nodes at Elo 400, 1200, 2000 and 2800;
- the process's peak physical footprint.

The results are also saved in the app's Documents folder.
