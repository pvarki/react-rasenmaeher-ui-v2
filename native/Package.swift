// swift-tools-version: 5.9
import PackageDescription

// The package and product name must be what `cap sync` derives from the npm name @opendefence/native.
let package = Package(
  name: "OpendefenceNative",
  platforms: [.iOS(.v17)],
  products: [
    .library(
      name: "OpendefenceNative",
      targets: ["OpenDefenceNative"])
  ],
  dependencies: [
    .package(name: "capacitor-ios", path: "../node_modules/@capacitor/ios")
  ],
  targets: [
    .target(
      name: "OpenDefenceNative",
      dependencies: [
        .product(name: "Capacitor", package: "capacitor-ios"),
        "EnrollmentCore",
      ],
      path: "ios/Sources/OpenDefenceNative"),
    // The Swift bindings are generated into this directory by scripts/generate-bindings.sh.
    .target(
      name: "EnrollmentCore",
      dependencies: ["EnrollmentCoreFFI"],
      path: "ios/Sources/EnrollmentCore"),
    .binaryTarget(name: "EnrollmentCoreFFI", path: "ios/EnrollmentCoreFFI.xcframework"),
  ]
)
