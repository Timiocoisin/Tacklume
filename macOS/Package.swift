// swift-tools-version: 6.0
import PackageDescription

let package = Package(
  name: "Tacklume", platforms: [.macOS(.v14)],
  products: [
    .library(name: "TacklumeCore", targets: ["TacklumeCore"]),
    .executable(name: "Tacklume", targets: ["Tacklume"]),
  ],
  targets: [
    .target(name: "TacklumeCore"),
    .executableTarget(name: "Tacklume", dependencies: ["TacklumeCore"]),
    .testTarget(name: "TacklumeCoreTests", dependencies: ["TacklumeCore"]),
  ], swiftLanguageModes: [.v5])
