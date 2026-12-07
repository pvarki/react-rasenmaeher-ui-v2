#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
PATH="$(dirname "$(rustup which cargo)"):$PATH"
export PATH
case "${1:-}" in
    apple|android) platform=$1 ;;
    *) printf '%s\n' 'Use: generate-bindings.sh apple|android [output-directory]' >&2; exit 2 ;;
esac

host_dir="${CARGO_TARGET_DIR:-target}/debug"
case "$(uname -s)" in
    Darwin) host_library="$host_dir/libenrollment_core.dylib" ;;
    Linux) host_library="$host_dir/libenrollment_core.so" ;;
    *) printf '%s\n' 'Build the bindings on macOS or Linux.' >&2; exit 2 ;;
esac

cargo build --locked -p enrollment-core --lib
generate() {
    cargo run --locked -p enrollment-core --features bindgen --bin uniffi-bindgen -- \
        generate --library "$host_library" --no-format --language "$1" --out-dir "$2"
}

if [ "$platform" = android ]; then
    out=${2:-android/build/generated/core}
    ndk=${ANDROID_NDK_HOME:-${ANDROID_HOME:?Set ANDROID_HOME or ANDROID_NDK_HOME}/ndk/28.2.13676358}
    case "$(uname -s)" in
        Darwin) host_tag=darwin-x86_64 ;;
        Linux) host_tag=linux-x86_64 ;;
    esac
    toolchain="$ndk/toolchains/llvm/prebuilt/$host_tag/bin"
    if ! grep -q '^Pkg.Revision = 28\.2\.13676358$' "$ndk/source.properties"; then
        printf '%s\n' 'Install Android NDK 28.2.13676358.' >&2
        exit 2
    fi
    generate kotlin "$out/kotlin"

    for triple in aarch64-linux-android x86_64-linux-android; do
        case "$triple" in
            aarch64-linux-android) abi=arm64-v8a ;;
            x86_64-linux-android) abi=x86_64 ;;
        esac
        compiler="$toolchain/${triple}31-clang"
        linker_var=$(printf '%s' "$triple" | tr '[:lower:]-' '[:upper:]_')
        env "CARGO_TARGET_${linker_var}_LINKER=$compiler" "CC=$compiler" \
            "AR=$toolchain/llvm-ar" \
            cargo build --locked --release -p enrollment-core --lib --target "$triple"
        mkdir -p "$out/jniLibs/$abi"
        cp "${CARGO_TARGET_DIR:-target}/$triple/release/libenrollment_core.so" "$out/jniLibs/$abi/"
    done
else
    out=${2:-ios}
    work="${CARGO_TARGET_DIR:-target}/apple-bindings"
    mkdir -p "$work" "$out/Sources/EnrollmentCore"
    generate swift "$work"
    cp "$work/EnrollmentCore.swift" "$out/Sources/EnrollmentCore/"
    mkdir -p "$work/headers"
    cp "$work/EnrollmentCoreFFI.h" "$work/headers/"
    cp "$work/EnrollmentCoreFFI.modulemap" "$work/headers/module.modulemap"

    for triple in aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios; do
        IPHONEOS_DEPLOYMENT_TARGET=17.0 \
            cargo build --locked --release -p enrollment-core --lib --target "$triple"
    done
    target_root=${CARGO_TARGET_DIR:-target}
    xcrun lipo -create "$target_root/aarch64-apple-ios-sim/release/libenrollment_core.a" \
        "$target_root/x86_64-apple-ios/release/libenrollment_core.a" -output "$work/libenrollment_core.a"

    rm -rf "$work/EnrollmentCoreFFI.xcframework"
    xcodebuild -create-xcframework \
        -library "$target_root/aarch64-apple-ios/release/libenrollment_core.a" -headers "$work/headers" \
        -library "$work/libenrollment_core.a" -headers "$work/headers" \
        -output "$work/EnrollmentCoreFFI.xcframework"
    rm -rf "$out/EnrollmentCoreFFI.xcframework"
    mv "$work/EnrollmentCoreFFI.xcframework" "$out/"
fi
