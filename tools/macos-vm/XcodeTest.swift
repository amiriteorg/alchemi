// Guest only. Parse Xcode's structured reports here so logs, test names,
// simulator identifiers, screenshots and assertion strings never cross the wire.
import CryptoKit
import Foundation

enum XcodeTest {
  struct Simulator: Codable {
    let device: String
    let runtime: String
    let appearance: String
    let contentSize: String

    func validate() throws {
      func valid(_ name: String, prefix: String) -> Bool {
        name.hasPrefix(prefix) && name.count > prefix.count && name.utf8.count <= 128
          && name.utf8.allSatisfy {
            (48...57).contains($0) || (65...90).contains($0) || (97...122).contains($0)
              || ".-".utf8.contains($0)
          }
      }
      guard valid(device, prefix: "com.apple.CoreSimulator.SimDeviceType."),
        valid(runtime, prefix: "com.apple.CoreSimulator.SimRuntime.iOS-"),
        ["light", "dark"].contains(appearance),
        ["large", "accessibility-extra-extra-extra-large"].contains(contentSize)
      else { throw WorkerError.invalid }
    }
  }

  struct Request: Codable {
    let files: [String: String]
    let scheme: String
    let project: String?
    let simulator: Simulator?
    let attempt: Int
  }

  struct Location: Codable {
    let file: String
    let line: Int
  }

  struct Observation: Codable {
    let id: String
    let ui: Bool
    let status: String
    let durationMs: Int
    let location: Location?
  }

  struct Reply: Codable {
    let version: Int
    let digest: String
    let tests: [Observation]
  }

  struct Summary: Decodable {
    struct Destination: Decodable {
      struct Device: Decodable {
        let platform: String
        let deviceId: String
      }
      let device: Device
      let passedTests, failedTests, skippedTests, expectedFailures: Int
    }
    let devicesAndConfigurations: [Destination]
    let result: String
    let totalTestCount, passedTests, failedTests, skippedTests, expectedFailures: Int
  }

  struct Tree: Decodable {
    struct Node: Decodable {
      struct Source: Decodable {
        let filePath: String
        let lineNumber: Int
      }
      let nodeType: String
      let nodeIdentifierURL: String?
      let result: String?
      let durationInSeconds: Double?
      let children: [Node]?
      let sourceLocation: Source?
    }
    let testNodes: [Node]
  }

  static func hash(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
  }

  static func observations(
    summary: Data, tests: Data, exit: Int32, simulator: String?, work: URL, files: [String: String]
  ) throws -> [Observation] {
    let report = try JSONDecoder().decode(Summary.self, from: summary)
    let tree = try JSONDecoder().decode(Tree.self, from: tests)
    guard report.devicesAndConfigurations.count == 1, let dest = report.devicesAndConfigurations.first,
      dest.device.platform == (simulator == nil ? "macOS" : "iOS Simulator"),
      simulator == nil || simulator == dest.device.deviceId,
      (1...10000).contains(report.totalTestCount),
      tree.testNodes.count == 1, let root = tree.testNodes.first, root.nodeType == "Test Plan",
      root.result == report.result
    else { throw WorkerError.invalid }
    let prefix = work.standardizedFileURL.path + "/"
    var rows = [Observation]()
    var ids = Set<String>()
    func walk(_ node: Tree.Node, ui: Bool?, depth: Int) throws {
      guard depth <= 32 else { throw WorkerError.invalid }
      let children = node.children ?? []
      switch node.nodeType {
      case "Test Plan", "Test Suite", "Unit test bundle", "UI test bundle":
        let target: Bool?
        switch node.nodeType {
        case "Test Plan" where depth == 0: target = nil
        case "Unit test bundle" where depth == 1: target = false
        case "UI test bundle" where depth == 1: target = true
        case "Test Suite" where ui != nil: target = ui
        default: throw WorkerError.invalid
        }
        let start = rows.count
        for child in children { try walk(child, ui: target, depth: depth + 1) }
        let group = rows[start...]
        guard !group.isEmpty, let outcome = node.result,
          ["Passed", "Failed", "Skipped"].contains(outcome),
          (outcome == "Failed") == group.contains(where: { $0.status == "Failed" }),
          outcome != "Skipped" || group.allSatisfy({ $0.status == "Skipped" })
        else { throw WorkerError.invalid }
      case "Test Case":
        guard let ui, let name = node.nodeIdentifierURL, name.hasPrefix("test://"),
          let result = node.result, ["Passed", "Failed", "Skipped", "Expected Failure"].contains(result),
          let time = node.durationInSeconds, time.isFinite, (0...300).contains(time),
          ids.insert(name).inserted, rows.count < report.totalTestCount,
          children.allSatisfy({
            ($0.children ?? []).isEmpty && ["Failure Message", "Source Code Reference", "Attachment", "Expression", "Test Value",
             "Runtime Warning", "Skip Message", "Expected Failure"].contains($0.nodeType)
          }),
          result == "Skipped" || !children.contains(where: { $0.nodeType == "Skip Message" }),
          result == "Failed" || !children.contains(where: { $0.nodeType == "Failure Message" })
        else { throw WorkerError.invalid }
        var location: Location?
        if result == "Failed",
          let source = children.first(where: { $0.nodeType == "Failure Message" })?.sourceLocation,
          source.filePath.hasPrefix(prefix)
        {
          let path = String(source.filePath.dropFirst(prefix.count))
          if path.hasSuffix(".swift"), files[path] != nil, source.lineNumber > 0 {
            location = Location(file: path, line: source.lineNumber)
          }
        }
        rows.append(Observation(id: hash(Data(name.utf8)), ui: ui, status: result,
          durationMs: Int((time * 1000).rounded(.up)), location: location))
      default:
        // Multiple configurations, retries or argument expansions need a distinct identity model.
        throw WorkerError.invalid
      }
    }
    try walk(root, ui: nil, depth: 0)
    let counts = Dictionary(grouping: rows, by: \.status).mapValues(\.count)
    guard rows.count == report.totalTestCount,
      report.passedTests == dest.passedTests, report.passedTests == counts["Passed", default: 0],
      report.failedTests == dest.failedTests, report.failedTests == counts["Failed", default: 0],
      report.skippedTests == dest.skippedTests, report.skippedTests == counts["Skipped", default: 0],
      report.expectedFailures == dest.expectedFailures,
      report.expectedFailures == counts["Expected Failure", default: 0],
      report.result == (report.failedTests == 0 ? "Passed" : "Failed"),
      exit == (report.failedTests == 0 ? 0 : 65)
    else { throw WorkerError.invalid }
    return rows.sorted { $0.id < $1.id }
  }

  static func execute(_ input: Data, work: URL) throws -> Data {
    let request = try JSONDecoder().decode(Request.self, from: input)
    let scheme = request.scheme
    guard (1...2).contains(request.attempt),
      !scheme.trimmingCharacters(in: .whitespaces).isEmpty,
      !scheme.hasPrefix("-"), scheme.utf8.count <= 128,
      scheme.utf8.allSatisfy({
        (48...57).contains($0) || (65...90).contains($0)
          || (97...122).contains($0) || " _.-".utf8.contains($0)
      })
    else { throw WorkerError.invalid }
    let package = SwiftBuild.Request(files: request.files, periphery: false,
      project: request.project, scheme: request.project == nil ? nil : scheme, simulator: false)
    let scratch = work.deletingLastPathComponent().appendingPathComponent(UUID().uuidString)
    let fs = FileManager.default
    let build = scratch.appendingPathComponent("build")
    _ = try package.command(build)
    try request.simulator?.validate()
    try fs.createDirectory(at: scratch, withIntermediateDirectories: false,
      attributes: [.posixPermissions: 0o700])
    defer { try? fs.removeItem(at: scratch) }
    try fs.createDirectory(at: scratch.appendingPathComponent("tmp"), withIntermediateDirectories: false)
    try package.unpack(in: work)
    func xcrun(_ args: [String]) throws -> Data {
      try SwiftBuild.run("/usr/bin/xcrun", args, in: work, scratch: scratch, compiler: false)
    }
    func simctl(_ args: [String]) throws -> String {
      String(decoding: try xcrun(["simctl"] + args), as: UTF8.self)
        .trimmingCharacters(in: .whitespacesAndNewlines)
    }
    var device: String?
    defer {
      if let device { _ = try? simctl(["delete", device]) }
    }
    if let sim = request.simulator {
      let id = try simctl(["create", "Alchemi-" + UUID().uuidString, sim.device, sim.runtime])
      guard UUID(uuidString: id) != nil else { throw WorkerError.invalid }
      device = id
      _ = try simctl(["bootstatus", id, "-b"])
      for (key, value) in [("appearance", sim.appearance), ("content_size", sim.contentSize)] {
        _ = try simctl(["ui", id, key, value])
        guard try simctl(["ui", id, key]) == value else { throw WorkerError.invalid }
      }
    }
    let bundle = scratch.appendingPathComponent("tests.xcresult")
    let destination = device.map { "platform=iOS Simulator,id=" + $0 } ?? "platform=macOS,arch=arm64"
    let args = (request.project.map { ["-project", $0] } ?? []) + [
      "-scheme", scheme, "-destination", destination, "-configuration", "Debug",
      "-derivedDataPath", build.path, "-disableAutomaticPackageResolution", "-skipPackageUpdates",
      "-parallel-testing-enabled", "NO", "-resultBundlePath", bundle.path,
      "CODE_SIGNING_ALLOWED=NO", "CODE_SIGNING_REQUIRED=NO", "test",
    ]
    let (exit, _) = try SwiftBuild.capture("/usr/bin/xcodebuild", args, in: work, scratch: scratch, compiler: true)
    guard exit == 0 || exit == 65 else { throw WorkerError.unavailable }
    func result(_ kind: String) throws -> Data {
      try xcrun(["xcresulttool", "get", "test-results", kind, "--path", bundle.path, "--compact"])
    }
    let rows = try observations(summary: result("summary"), tests: result("tests"), exit: exit,
      simulator: device, work: work, files: request.files)
    let reply = try JSONEncoder().encode(Reply(version: 1, digest: hash(input), tests: rows))
    guard reply.count <= Stage.xcodeTest.outputLimit else { throw WorkerError.invalid }
    return reply
  }
}
