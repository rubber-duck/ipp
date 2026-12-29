# Native iPhone Metal gallery

The iPhone owns the Worlds, asset reads, simulation clock, Metal command buffers and UIKit drawable. The Mac authors the shared gallery and requests completed frames over a USB-forwarded loopback WebSocket. The app opens to a black surface until a gallery client selects the root output. The benchmark runs the native gallery's 1600 × 900 viewport in landscape and saves its images outside timing windows.

The [native gallery manifest](../demos/shared/native-assets.json) supplies bundle products and read mounts for the application, shared Host and benchmark drivers. CMake generates the app’s mount table for the [UIKit Host interface](../../crates/ipp-metal-host/include/ipp_ios.h).

## Build and install

Use Xcode with the iOS SDK, CMake, the pinned Rust toolchain, and `iproxy` from libusbmuxd. Sign in to Xcode with an Apple Account, select its development team, and enable Developer Mode on the paired iPhone. A free Personal Team supports local device testing. [Apple device setup](https://developer.apple.com/documentation/xcode/running-your-app-on-simulated-or-physical-devices)

From the repository root, prepare the gallery assets and benchmark driver with the normal build tools. Use a unique bundle identifier your team can provision. The example uses shell variables for the signing team and device selected in Xcode.

```sh
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
rustup target add aarch64-apple-ios
python3 tools/ipp.py build typescript font-assets gallery-assets
cmake -S examples/ios-gallery -B target/ios-gallery/device -G Xcode \
  -DCMAKE_SYSTEM_NAME=iOS -DCMAKE_OSX_SYSROOT=iphoneos \
  -DCMAKE_OSX_DEPLOYMENT_TARGET=17.0 -DCMAKE_OSX_ARCHITECTURES=arm64 \
  -DIPP_BUNDLE_ID="$BUNDLE_ID"
xcodebuild -project target/ios-gallery/device/IPPGallery.xcodeproj \
  -target IPPGallery -configuration Release -allowProvisioningUpdates \
  -allowProvisioningDeviceRegistration DEVELOPMENT_TEAM="$TEAM_ID" CODE_SIGNING_ALLOWED=YES
xcrun devicectl device install app --device "$DEVICE" target/ios-gallery/device/Release-iphoneos/IPPGallery.app
xcrun devicectl device process launch --device "$DEVICE" "$BUNDLE_ID"
```

For compile-only verification, configure with `-DCMAKE_XCODE_ATTRIBUTE_CODE_SIGNING_ALLOWED=NO` and build with `cmake --build target/ios-gallery/device --config Release --target IPPGallery`.

## Measure

Keep the app in the foreground. The Mac reads the contract exported by the running device and generates its client. The app reads the bundled gallery meshes, textures, fonts and animation assets locally.

```sh
node tools/performance/ios-gallery.mjs --device "$DEVICE" --bundle-id "$BUNDLE_ID"
```

The runner measures all seven scenes plus streaming Charts, with three alternating-order repetitions. Use `--cases shapes,particles,cockpit`, `--frames N`, or `--repetitions N` to narrow a run. It records asset readiness, failed draws, an image check across the center of the completed frame and the raw captures. Ordinary timing counts submitted presentation sequences per elapsed second. Request intervals include USB and client scheduling. A presented screen frame may also be limited by drawable availability.

For separate Metal command-buffer timings configure a second build directory with `-DIPP_INSTRUMENTATION=ON`, then build, install, launch, and run the same driver again. The report records timing availability, valid sample count, dropped records, median and p95 in milliseconds. Profiling waits for GPU completion and changes throughput. Results and images are written under `target/performance/ios-gallery/`.

For integration checks on an Apple silicon Mac, use the Rust target `aarch64-apple-ios-sim`, CMake SDK `iphonesimulator`, and `xcrun simctl install` and `launch` on a booted simulator. Run the same driver with `--simulator UUID`. Simulator reports identify the simulated Metal device.

## WebView rendering

The gallery registers the bundled [signal monitor](web/signal.html) as `gallery:signal` with the [WebKit provider](../../crates/ipp-render-metal/README.md#webkit-pages). Any connected client can use that name as a CanvasHtml source. The gallery leaves its root output under client control.

An embedding app links WebKit and passes an optional [page table](../../crates/ipp-metal-host/include/ipp_ios.h) to `ipp_ios_run`. Keep the main queue running while the Host runs on its dedicated thread. Supply a clipped, noninteractive container attached to the application window. The [example](main.m) uses a zero-sized view behind the Metal surface so browser content appears only in the rendered scene.

To exercise the running gallery on a simulator, set `DEVICE` to its UUID and `BUNDLE_ID` to the installed app identifier. Wait for the Host to bind its loopback port, then generate a matching client from its exported contract. Run from the repository root with Xcode selected.

```sh
python tools/ipp.py build typescript
out=$(mktemp -d target/ios-gallery/webkit.XXXXXX)
mkdir "$out/client"
data=$(xcrun simctl get_app_container "$DEVICE" "$BUNDLE_ID" data)
cp "$data/Documents/contract.bin" "$out/"
python tools/ipp.py _operation gallery-device-client "$out"
node tests/rendering/drivers/ios-webkit.mjs "$out"
```

The [driver](../../tests/rendering/drivers/ios-webkit.mjs) accepts a forwarded WebSocket URL as its second argument for a paired device. Use that device’s contract. The [shared scenario](../../tests/rendering/scenarios/metal-webkit.ts) checks completed Metal pixels across repaint, resize and source changes and writes PNG captures into the output directory.
