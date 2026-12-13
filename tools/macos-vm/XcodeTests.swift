// Trusted worker tests only. Never accept a source directory or scheme from the caller.
import Foundation

@main
enum XcodeTests {
  static func run(_ clean: Bool, simulator: XcodeTest.Simulator? = nil) throws -> [String] {
    let fs = FileManager.default
    let work = fs.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try fs.createDirectory(at: work, withIntermediateDirectories: false)
    defer { try? fs.removeItem(at: work) }
    let file = "Tests/AurumTests/Probe.swift"
    let sources = [
      "Package.swift": """
        // swift-tools-version: 6.0
        import PackageDescription
        let package = Package(name: "Aurum", platforms: [.macOS(.v14), .iOS(.v17)],
          products: [.library(name: "Aurum", targets: ["Aurum"])],
          targets: [.target(name: "Aurum"), .testTarget(name: "AurumTests", dependencies: ["Aurum"])])
        """,
      "Sources/Aurum/Add.swift": "public func sum(_ x: Int) -> Int { x + 1 }",
      file: """
        import XCTest
        import Testing
        import Aurum
        final class Probe: XCTestCase {
          func testGood() { XCTAssertEqual(sum(1), 2) }
          func testBad() { XCTAssertEqual(sum(1), \(clean ? 2 : 3), "PRIVATE_MESSAGE") }
          func testSkipped() throws { try XCTSkipIf(\(!clean), "PRIVATE_SKIP") }
        }
        @Test func example() { #expect(sum(0) == 1) }
        """,
    ]
    let files = sources.mapValues { $0.utf8.map { String(format: "%02x", $0) }.joined() }
    let input = try JSONEncoder().encode(XcodeTest.Request(files: files, scheme: "Aurum",
      project: nil, simulator: simulator, attempt: clean ? 2 : 1))
    let data = try XcodeTest.execute(input, work: work)
    let text = String(decoding: data, as: UTF8.self)
    for secret in ["PRIVATE_", "testBad", "example()", work.path, "test://"] {
      precondition(!text.contains(secret))
    }
    let reply = try JSONDecoder().decode(XcodeTest.Reply.self, from: data)
    precondition(reply.version == 1 && reply.digest == XcodeTest.hash(input))
    let rows = reply.tests
    precondition(rows.count == 4 && rows.allSatisfy { !$0.ui && $0.id.count == 64 })
    precondition(rows.filter { $0.status == "Passed" }.count == (clean ? 4 : 2))
    if !clean {
      precondition(rows.filter { $0.status == "Skipped" }.count == 1)
      let location = rows.first { $0.status == "Failed" }?.location
      precondition(location?.file == file && location?.line == 6)
    }
    return rows.map(\.id)
  }

  static func simulator() throws -> XcodeTest.Simulator {
    struct List: Decodable {
      struct Runtime: Decodable {
        struct Device: Decodable { let identifier: String }
        let identifier: String
        let isAvailable: Bool
        let supportedDeviceTypes: [Device]?
      }
      let runtimes: [Runtime]
    }
    let temp = FileManager.default.temporaryDirectory
    let data = try SwiftBuild.run("/usr/bin/xcrun", ["simctl", "list", "runtimes", "-j"],
      in: temp, scratch: temp, compiler: false)
    for runtime in try JSONDecoder().decode(List.self, from: data).runtimes
    where runtime.isAvailable && runtime.identifier.contains(".iOS-") {
      if let device = runtime.supportedDeviceTypes?.first(where: { $0.identifier.contains(".iPhone-") }) {
        return XcodeTest.Simulator(device: device.identifier, runtime: runtime.identifier,
          appearance: "dark", contentSize: "accessibility-extra-extra-extra-large")
      }
    }
    throw WorkerError.unavailable
  }

  static func checkParser() throws {
    let counts = #""passedTests":1,"failedTests":0,"skippedTests":0,"expectedFailures":0"#
    let summary = """
      {"result":"Passed","totalTestCount":1,\(counts),"devicesAndConfigurations":[
        {"device":{"platform":"iOS Simulator","deviceId":"requested"},\(counts)}]}
      """
    let test = """
      {"nodeType":"Test Case","result":"Passed","durationInSeconds":0.0011,
        "nodeIdentifierURL":"test://example/one"}
      """
    func read(_ cases: String, _ report: String, _ id: String = "requested", _ code: Int32 = 0)
      throws -> [XcodeTest.Observation]
    {
      let tree = """
        {"testNodes":[{"nodeType":"Test Plan","result":"Passed","children":[
          {"nodeType":"UI test bundle","result":"Passed","children":[\(cases)]}]}]}
        """
      return try XcodeTest.observations(summary: Data(report.utf8), tests: Data(tree.utf8),
        exit: code, simulator: id, work: URL(fileURLWithPath: "/sample"), files: [:])
    }
    let valid = try read(test, summary)
    precondition(valid.count == 1 && valid[0].ui && valid[0].durationMs == 2)
    precondition((try? read("", summary)) == nil)
    precondition((try? read(test, summary, "other")) == nil)
    precondition((try? read(test, summary, "requested", 65)) == nil)
    precondition((try? read(test, summary.replacingOccurrences(of: ":1", with: ":2"))) == nil)
    let pair = summary.replacingOccurrences(of: ":1", with: ":2")
    precondition((try? read(test + "," + test, pair)) == nil)
    let retry = test.replacingOccurrences(of: "Test Case", with: "Repetition")
    precondition((try? read(retry, summary)) == nil)
  }

  static func main() throws {
    try checkParser()
    let first = try run(false)
    let second = try run(true)
    precondition(first == second)
    print("XCTest and Swift Testing pass, failure, skip and redaction checks passed")
    if ProcessInfo.processInfo.environment["ALCHEMI_TEST_IOS"] == "1" {
      let mobile = try run(false, simulator: simulator())
      precondition(first == mobile)
      print("Temporary iOS simulator with dark appearance and accessibility text passed")
    }
  }
}
