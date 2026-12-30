# Rules: Android

`crates/android`, `android/`. Design: ANDROID-SPEC.md. The phones' shared rules are in audio.md and interface.md.

- **Build with `-p android`, always.** A workspace build unifies the desktop's features into the phone's `frontend`. ANDROID-SPEC §2.1
- **Java calls go to the Activity `java::init` was given.** `ndk_context` holds the Application, which has no `requestPermissions` and none of our methods. `java::with_activity`
- **Java reaches Rust through registered natives.** NativeActivity opens our library itself, so an exported `Java_…` symbol is not found. `native_method!`
- **`enableOnBackInvokedCallback="false"` stays in the manifest.** Without it Android 16 never delivers Back, and no Back handler runs. `AndroidManifest.xml`
- **A word the keyboard is composing is not in the field's `text`.** What acts on a field commits it first, by losing and taking back the focus. A new field does the same. `commit-composition`, `Field.commit`
- **The service's type follows the room**: `microphone` in one, `specialUse` in the lobby. `VoiceService`, `sync_keep_alive`
- **An alert's chime asks the host first.** Call audio ignores the ringer. Joins and leaves are part of the call and do not ask. `play_alert_chime`, `chime_route`
- **Off screen a phone notifies instead of chiming**, and only while connected. There is no push. `app/alerts.rs`
- **Launch the app as the icon does.** Resolve the launcher activity, then start that component. `am` exits 0 on errors: read its words. `android/run.ps1`
- **PowerShell scripts are ASCII, with a UTF-8 BOM.** Windows PowerShell 5.1 reads a file without one in the system's code page, where a dash becomes a quote. `android/run.ps1`
- **In `build.gradle.kts` import `java.*` classes at the top.** Written out in full, `java` is the project's extension.
