# Rival measure for Android

The real-device measurements for NET-2204, the same as the iPhone's `apple/RivalMeasure.swiftpm`.

```sh
cd android
./gradlew :measure-app:assembleRelease      # measure-app/build/outputs/apk/release/measure-app-release.apk
measure-app/run.sh                          # install on the connected phone, measure, print the results
```

On the phone itself, open **Rival measure** and tap **Measure**. When `done` appears (well under a minute), tap
**Share results**. The results are also saved as `rival-measure-<time>.txt` in the app's files folder.

It records:
- the device;
- cold start: the first engine, which loads the native library, then a second engine's construction;
- the first 1 s search;
- full-strength nodes per second over 8 positions (1 s each);
- mean and maximum move time and nodes at Elo 400, 1200, 2000 and 2800;
- the process's peak resident memory (VmHWM) and native heap.

The build is a release build, minified as an app would be, signed with the debug key so `adb` installs it.
