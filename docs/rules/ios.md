# Rules: iPhone

`crates/ios`, `ios/`. Design: IOS-SPEC.md. The phones' shared rules are in audio.md, interface.md and android.md (chimes, notifications).

- **Build with `-p ios`, always.** The reason is Android's. IOS-SPEC §2.1
- **`target_os = "ios"` is not macOS.** A `cfg` for one does not cover the other, and crates declare different functions for each. `set_tclass_v6` in `transport/src/udp.rs`
- **The event loop never returns, and a suspended app is ended without notice.** What must survive is saved when it changes, or in the background hook. The app may not end itself. `persist_for_background`, `HOST_CAN_QUIT`
- **In `define_class!`, a protocol's methods go inside its `unsafe impl` block.** A Debug build checks there at run time. UIKit's delegates are weak: keep them alive yourself. `crates/ios/src/host.rs`
- **A pinch by touch is not a scale.** Slint multiplies increments, so twice the distance reads as 2.7. The viewer takes `1 + ln(scale)`; a trackpad's pinch is right as it is. Look again at a Slint upgrade. `pinch-from-touch`
- **The voice unit's bypass is read back after it starts.** `native/vpio.rs`
- **A usage string is in `ios/project.yml` and in all three `InfoPlist.strings`.** iOS ends an app that asks for a permission without one. `ios/Resources`
