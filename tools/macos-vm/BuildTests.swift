// Trusted synthetic inputs only. Never accept a project path or candidate code here.
import Foundation

@main struct BuildTests {
  static let manifest = """
    // swift-tools-version: 5.9
    import PackageDescription
    let package = Package(name: "Aurum", targets: [.target(name: "Aurum")])
    """
  static let source = """
    final class Cache {
      static let shared = Cache()
      private var entries = 0
    }
    func unusedFunction() -> Int { 4 }
    func refresh() {
      let discarded = "PRIVATE_LABEL"
      unusedFunction()
    }
    """
  static let path = "Sources/Aurum/Gold.swift"

  // Minimal static library with a single sources phase and no scripts or dependencies.
  static let project = """
    // !$*UTF8*$!
    { archiveVersion = 1; objectVersion = 56; rootObject = A1; objects = {
      A1 = { isa = PBXProject; buildConfigurationList = A2; compatibilityVersion = "Xcode 14.0";
        mainGroup = A3; productRefGroup = A4; targets = (A5,); };
      A2 = { isa = XCConfigurationList; buildConfigurations = (A6,); defaultConfigurationName = Debug; };
      A3 = { isa = PBXGroup; children = (A4,A7,); sourceTree = "<group>"; };
      A4 = { isa = PBXGroup; children = (A8,); name = Products; sourceTree = "<group>"; };
      A5 = { isa = PBXNativeTarget; buildConfigurationList = A9; buildPhases = (B1,); name = Aurum;
        productName = Aurum; productReference = A8; productType = "com.apple.product-type.library.static"; };
      A6 = { isa = XCBuildConfiguration; name = Debug; buildSettings = {
        SWIFT_VERSION = 5.0; SDKROOT = macosx; MACOSX_DEPLOYMENT_TARGET = 14.0; }; };
      A7 = { isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = "Sources/Aurum/Gold.swift"; sourceTree = "<group>"; };
      A8 = { isa = PBXFileReference; explicitFileType = archive.ar; path = libAurum.a; sourceTree = BUILT_PRODUCTS_DIR; };
      A9 = { isa = XCConfigurationList; buildConfigurations = (B2,); defaultConfigurationName = Debug; };
      B1 = { isa = PBXSourcesBuildPhase; files = (B3,); };
      B2 = { isa = XCBuildConfiguration; name = Debug; buildSettings = { PRODUCT_NAME = Aurum; }; };
      B3 = { isa = PBXBuildFile; fileRef = A7; };
    }; }
    """
  static func rejected(_ test: () throws -> Void) {
    do {
      try test()
      fatalError("invalid input accepted")
    } catch {}
  }

  static func main() throws {
    let fs = FileManager.default
    let temp = fs.temporaryDirectory.resolvingSymlinksInPath().appendingPathComponent(
      UUID().uuidString)
    try fs.createDirectory(
      at: temp, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    defer { try? fs.removeItem(at: temp) }
    let periphery = ProcessInfo.processInfo.environment["ALCHEMI_TEST_PERIPHERY"]
    func check(_ code: String, scan: Bool = false, xcode: Bool = false, ios: Bool = false) throws
      -> SwiftBuild.Result
    {
      let work = temp.appendingPathComponent(UUID().uuidString)
      try fs.createDirectory(at: work, withIntermediateDirectories: false)
      let configuration =
        ios
        ? project.replacingOccurrences(
          of: "SDKROOT = macosx; MACOSX_DEPLOYMENT_TARGET = 14.0;",
          with: "SDKROOT = iphoneos; IPHONEOS_DEPLOYMENT_TARGET = 16.0;") : project
      let setup =
        xcode ? ["Aurum.xcodeproj/project.pbxproj": configuration] : ["Package.swift": manifest]
      let files = setup.merging([path: code]) { old, _ in old }.mapValues {
        $0.utf8.map { String(format: "%02x", $0) }.joined()
      }
      let request = SwiftBuild.Request(
        files: files, periphery: scan, project: xcode ? "Aurum.xcodeproj" : nil,
        scheme: xcode ? "Aurum" : nil, simulator: ios)
      let data = try JSONEncoder().encode(request)
      let response = try SwiftBuild.execute(
        data, work: work, peripheryPath: periphery ?? "/unavailable")
      let report = try JSONDecoder().decode(SwiftBuild.Result.self, from: response)
      precondition(
        report.version == 1 && report.strict && report.indexed == [path] && report.periphery == scan
      )
      let reply = String(decoding: response, as: UTF8.self)
      precondition(
        !reply.contains("PRIVATE_") && !reply.contains("unusedFunction")
          && !reply.contains(temp.path))
      return report
    }
    let report = try check(source, scan: periphery != nil)
    let warnings = report.signals.filter { $0.kind != "unused" }
    precondition(warnings.map(\.kind) == ["concurrency", "unused-binding", "unused-result"])
    precondition(warnings.map(\.line) == [2, 7, 8])
    if periphery != nil {
      precondition(report.signals.filter { $0.kind == "unused" }.map(\.line) == [1, 5, 6])
      print("Periphery locations passed")
    } else {
      print("Periphery skipped (set ALCHEMI_TEST_PERIPHERY)")
    }
    let library = try check(source, scan: periphery != nil, xcode: true)
    precondition(library.signals == report.signals)
    print("Xcode library diagnostics matched SwiftPM")
    if ProcessInfo.processInfo.environment["ALCHEMI_TEST_IOS"] == "1" {
      let ios = try check(source, xcode: true, ios: true)
      precondition(ios.signals == warnings)
      print("iOS Simulator build diagnostics matched SwiftPM")
    } else {
      print("iOS build skipped (set ALCHEMI_TEST_IOS=1)")
    }
    let more = try check(
      """
      @available(*, deprecated, message: "PRIVATE_TEXT")
      func old() {}
      public func run() { old() }
      #warning("concurrency PRIVATE_TEXT")
      """)
    precondition(more.signals.map(\.kind) == ["deprecated", "warning"])
    let clean = try check("public func add(_ n: Int) -> Int { n + 1 }")
    precondition(clean.signals.isEmpty)
    rejected { _ = try check("public func broken(") }
    rejected { _ = try SwiftBuild.index(temp, sources: [path]) }
    for key in ["../bad.swift", "/tmp/bad.swift", "a//b", ".build/x", "x:y"] {
      rejected {
        try SwiftBuild.Request(
          files: [key: "00"], periphery: false, project: nil, scheme: nil, simulator: false
        ).unpack(in: temp)
      }
    }
    for invalid in ["Other.swift:2:1", "\(path):0:1", "\(path):1:bad"] {
      rejected {
        _ = try SwiftBuild.diagnostics(
          Data("\(invalid): warning: test".utf8), work: temp, sources: [path])
      }
    }
    let xcode = SwiftBuild.Request(
      files: ["App.xcodeproj/project.pbxproj": ""], periphery: false, project: "App.xcodeproj",
      scheme: "App", simulator: true)
    let (binary, flags) = try xcode.command(temp)
    precondition(
      binary == "/usr/bin/xcodebuild" && flags.contains("generic/platform=iOS Simulator")
        && flags.contains("CODE_SIGNING_ALLOWED=NO")
        && flags.contains("SWIFT_STRICT_CONCURRENCY=complete"))
    print("Swift build warnings, clean control and rejection checks passed")
  }
}
