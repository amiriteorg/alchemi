// swift-tools-version: 6.0
import PackageDescription

let package = Package(
  name: "Aurum",
  platforms: [.macOS(.v14), .iOS(.v17)],
  products: [.library(name: "Aurum", targets: ["Aurum"])],
  targets: [.target(name: "Aurum"), .testTarget(name: "AurumTests", dependencies: ["Aurum"])]
)
