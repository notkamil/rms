# Android release

The volunteer app uses application ID `global.icpc.rms` and label **RMS**. It is installed separately from the older `org.icpc.checkin` development app; local queues and approvals do not move between them. Before switching a working phone, upload or resolve every pending operation in the old app. Approve the new installation in the admin UI.

## Build and sign

Build on a machine with JDK 17, Android SDK platform 35 and build tools 35.0.0. Create a private release keystore with Android Studio or `keytool` and store it outside this repository. Back it up securely: future updates to the same application ID must use the same signing key. Never commit the keystore or its passwords.

Set `RMS_ANDROID_KEYSTORE` to its absolute path and `RMS_ANDROID_KEY_ALIAS` to the alias, then run:

```sh
RMS_ANDROID_KEYSTORE=/private/path/rms-release.jks RMS_ANDROID_KEY_ALIAS=rms ./infra/build-android-release.sh
```

The script prompts for the keystore and key passwords, builds the release APK, verifies its signature with `apksigner`, and prints its SHA-256 hash. For unattended builds it also accepts `RMS_ANDROID_STORE_PASSWORD` and `RMS_ANDROID_KEY_PASSWORD` from the environment. The APK remains in ignored `android/app/build/outputs/apk/release/app-release.apk`; copy it to a release location only after verification. Do not put signing passwords in a tracked file or shell command line.

Before each public update, increase `versionCode` in `android/app/build.gradle.kts`; set `versionName` to the displayed release version. Install the signed APK on a test phone and verify HTTPS connection, installation approval, a registration and badge action, and synchronization before distributing it to volunteers. The CI Android job builds an unsigned release variant without a private key; it does not create a distributable APK.
