// Guest only. Never accept a command, compiler path or environment from the project.
import CryptoKit
import Foundation

enum SwiftBuild {
  struct Request: Codable {
    let files: [String: String]
    let periphery: Bool
    let project: String?
    let scheme: String?
    let simulator: Bool

    func unpack(in work: URL) throws {
      guard files.count <= 4096 else { throw WorkerError.invalid }
      var size = 0
      for (name, hex) in files {
        size += name.utf8.count + hex.utf8.count / 2
        guard size <= 16 * 1024 * 1024, hex.utf8.count <= 4 * 1024 * 1024,
          !name.split(separator: "/", omittingEmptySubsequences: false).contains(where: {
            $0.isEmpty || $0.hasPrefix(".")
          }), !name.contains("\\"), !name.contains(":"),
          name.rangeOfCharacter(from: .controlCharacters) == nil
        else { throw WorkerError.invalid }
        var bytes = Data()
        var iter = hex.utf8.makeIterator()
        func digit(_ b: UInt8) throws -> UInt8 {
          switch b {
          case 48...57: return b - 48
          case 97...102: return b - 87
          default: throw WorkerError.invalid
          }
        }
        while let a = iter.next() {
          guard let b = iter.next() else { throw WorkerError.invalid }
          bytes.append(try digit(a) * 16 + digit(b))
        }
        guard !name.hasSuffix(".swift") || String(data: bytes, encoding: .utf8) != nil
        else { throw WorkerError.invalid }
        let dest = work.appendingPathComponent(name)
        try FileManager.default.createDirectory(
          at: dest.deletingLastPathComponent(), withIntermediateDirectories: true)
        try bytes.write(to: dest, options: .withoutOverwriting)
      }
    }

    func command(_ scratch: URL) throws -> (String, [String]) {
      if let project, let scheme {
        guard project.hasSuffix(".xcodeproj"), !project.hasPrefix("-"),
          files[project + "/project.pbxproj"] != nil,
          !scheme.trimmingCharacters(in: .whitespaces).isEmpty,
          !scheme.hasPrefix("-"), scheme.utf8.count <= 128,
          scheme.utf8.allSatisfy({
            (48...57).contains($0) || (65...90).contains($0)
              || (97...122).contains($0) || " _.-".utf8.contains($0)
          })
        else { throw WorkerError.invalid }
        return (
          "/usr/bin/xcodebuild",
          [
            "-project", project, "-scheme", scheme, "-destination",
            simulator ? "generic/platform=iOS Simulator" : "generic/platform=macOS",
            "-configuration", "Debug", "-derivedDataPath", scratch.path,
            "-disableAutomaticPackageResolution", "-skipPackageUpdates",
            "CODE_SIGNING_ALLOWED=NO", "CODE_SIGNING_REQUIRED=NO",
            "SWIFT_STRICT_CONCURRENCY=complete", "COMPILER_INDEX_STORE_ENABLE=YES",
            "OTHER_SWIFT_FLAGS=$(inherited) -strict-concurrency=complete -Xfrontend -debug-diagnostic-names",
            "build",
          ]
        )
      }
      guard project == nil, scheme == nil, !simulator, files["Package.swift"] != nil
      else { throw WorkerError.invalid }
      return (
        "/usr/bin/swift",
        [
          "build", "--jobs", "2", "--scratch-path", scratch.path,
          "--enable-index-store", "--disable-automatic-resolution",
          "-Xswiftc", "-strict-concurrency=complete", "-Xswiftc", "-diagnostic-style", "-Xswiftc",
          "llvm",
          "-Xswiftc", "-Xfrontend", "-Xswiftc", "-debug-diagnostic-names",
        ]
      )
    }
  }

  struct Signal: Codable, Hashable {
    let file: String
    let line: Int
    let column: Int
    let kind: String
  }

  struct Result: Codable {
    let version: Int
    let digest: String
    let strict: Bool
    let periphery: Bool
    let indexed: [String]
    let signals: [Signal]
  }

  static func run(
    _ executable: String, _ arguments: [String], in work: URL,
    scratch: URL, compiler: Bool
  ) throws -> Data {
    let (status, data) = try capture(executable, arguments, in: work, scratch: scratch, compiler: compiler)
    guard status == 0 else { throw WorkerError.unavailable }
    return data
  }

  static func capture(
    _ executable: String, _ arguments: [String], in work: URL, scratch: URL, compiler: Bool
  ) throws -> (Int32, Data) {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    process.arguments = arguments
    process.currentDirectoryURL = work
    process.environment = [
      "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": scratch.path,
      "TMPDIR": scratch.appendingPathComponent("tmp").path + "/",
      "GIT_TERMINAL_PROMPT": "0", "LANG": "en_US.UTF-8", "TERM": "dumb",
    ]
    process.standardInput = FileHandle.nullDevice
    let pipe = Pipe()
    process.standardOutput = pipe
    if compiler {
      process.standardError = pipe
    } else {
      process.standardError = FileHandle.nullDevice
    }
    try process.run()
    var data = Data()
    let limit = compiler ? 8 * 1024 * 1024 : Stage.swiftBuild.outputLimit
    while let chunk = try pipe.fileHandleForReading.read(
      upToCount: min(65536, limit + 1 - data.count)), !chunk.isEmpty
    {
      data.append(chunk)
      guard data.count <= limit else {
        process.terminate()
        throw WorkerError.invalid
      }
    }
    process.waitUntilExit()
    guard process.terminationReason == .exit else { throw WorkerError.unavailable }
    return (process.terminationStatus, data)
  }

  // A fresh index must include an unambiguous record for a submitted source.
  // This is a minimum coverage check, not a claim that every target was built.
  static func index(_ directory: URL, sources: Set<String>) throws -> (URL, [String]) {
    let fs = FileManager.default
    let byName = Dictionary(grouping: sources, by: { String($0.split(separator: "/").last!) })
    var failed = false
    guard
      let entries = fs.enumerator(
        at: directory, includingPropertiesForKeys: [.isRegularFileKey],
        errorHandler: { _, _ in
          failed = true
          return false
        })
    else { throw WorkerError.unavailable }
    var matches = [URL: Set<String>]()
    var units = Set<URL>()
    for case let file as URL in entries {
      let parent = file.deletingLastPathComponent()
      if parent.lastPathComponent == "units",
        try file.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true
      {
        units.insert(parent.deletingLastPathComponent())
      }
      let records = parent.deletingLastPathComponent()
      guard records.lastPathComponent == "records",
        let split = file.lastPathComponent.range(of: ".swift-", options: .backwards),
        let paths = byName[String(file.lastPathComponent[..<split.upperBound].dropLast())],
        paths.count == 1,
        try file.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true
      else { continue }
      matches[records.deletingLastPathComponent(), default: []].insert(paths[0])
    }
    guard !failed, matches.count == 1, let (version, files) = matches.first, units.contains(version)
    else { throw WorkerError.invalid }
    return (version.deletingLastPathComponent(), files.sorted())
  }

  static func execute(
    _ input: Data, work: URL, peripheryPath: String = "/opt/alchemi/bin/periphery"
  ) throws -> Data {
    let request = try JSONDecoder().decode(Request.self, from: input)
    let sources = Set(request.files.keys.filter { $0.hasSuffix(".swift") && $0 != "Package.swift" })
    guard !sources.isEmpty else { throw WorkerError.invalid }
    let scratch = work.deletingLastPathComponent().appendingPathComponent(UUID().uuidString)
    let fs = FileManager.default
    try fs.createDirectory(
      at: scratch, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    defer { try? fs.removeItem(at: scratch) }
    try fs.createDirectory(
      at: scratch.appendingPathComponent("tmp"), withIntermediateDirectories: false)
    let build = scratch.appendingPathComponent("output")
    let (executable, arguments) = try request.command(build)
    try request.unpack(in: work)
    let output = try run(executable, arguments, in: work, scratch: scratch, compiler: true)
    let (store, indexed) = try index(build, sources: sources)
    var signals = try diagnostics(output, work: work, sources: sources)
    if request.periphery {
      var args = [
        "scan", "--skip-build", "--index-store-path", store.path, "--format", "json",
        "--disable-update-check", "--quiet",
      ]
      if let project = request.project, let scheme = request.scheme {
        args += ["--project", project, "--schemes", scheme]
      }
      let data = try run(peripheryPath, args, in: work, scratch: scratch, compiler: false)
      let rows = try JSONDecoder().decode([Declaration].self, from: data)
      for row in rows {
        signals.insert(try signal(row.location, kind: row.hint(), work: work, sources: sources))
      }
    }
    let digest = SHA256.hash(data: input).map { String(format: "%02x", $0) }.joined()
    let sorted = signals.sorted {
      ($0.file, $0.line, $0.column, $0.kind) < ($1.file, $1.line, $1.column, $1.kind)
    }
    let reply = try JSONEncoder().encode(
      Result(
        version: 1, digest: digest, strict: true, periphery: request.periphery, indexed: indexed,
        signals: sorted))
    guard reply.count <= Stage.swiftBuild.outputLimit else { throw WorkerError.invalid }
    return reply
  }
}
