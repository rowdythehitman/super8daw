#!/usr/bin/env bash
# Build the Android APK locally (the GitHub workflow does the same thing).
# Needs: rustup target add aarch64-linux-android, cargo install cargo-ndk,
#        ANDROID_NDK_HOME (NDK r26+), ANDROID_HOME (SDK with platform 34), JDK 17 and gradle 8.9.
set -euo pipefail
cd "$(dirname "$0")"
cargo ndk -t arm64-v8a -P 26 -o android/app/src/main/jniLibs build --release --lib
(cd android && gradle assembleRelease)
echo "APK: android/app/build/outputs/apk/release/app-release.apk"
