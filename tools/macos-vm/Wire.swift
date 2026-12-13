import Foundation

// One request per VM. Both ends know the operation table. No command strings on the wire.
enum Stage: UInt8, CaseIterable {
  case build = 1
  case typecheck, test, node, python, nodeTests, pythonTests, nodeAPI, pythonAPI, swiftBuild, xcodeTest

  var name: String {
    switch self {
    case .build: "build"
    case .typecheck: "typecheck"
    case .test: "test"
    case .node: "node"
    case .python: "python"
    case .nodeTests: "node-tests"
    case .pythonTests: "python-tests"
    case .nodeAPI: "node-api"
    case .pythonAPI: "python-api"
    case .swiftBuild: "swift-build"
    case .xcodeTest: "xcode-test"
    }
  }

  var usesXcode: Bool { self == .swiftBuild || self == .xcodeTest }
  var outputLimit: Int { usesXcode ? 2 * 1024 * 1024 : isScript ? 0 : Frame.outputLimit }
  var isScript: Bool { self == .build || self == .typecheck || self == .test }
}

enum WorkerError: Error { case invalid, unavailable }

struct Frame: Equatable, Sendable {
  static let port: UInt32 = 49001
  static let inputLimit = 64 * 1024 * 1024
  static let outputLimit = 65536
  let code: UInt8
  let body: Data

  func send(to pipe: FileHandle) throws {
    guard body.count <= Self.inputLimit else { throw WorkerError.invalid }
    var length = UInt32(body.count).bigEndian
    var header = Data([65, 76, 67, 1, code])
    withUnsafeBytes(of: &length) { header.append(contentsOf: $0) }
    try pipe.write(contentsOf: header)
    try pipe.write(contentsOf: body)
  }

  static func receive(from pipe: FileHandle, limit: Int) throws -> Frame {
    func read(_ count: Int) throws -> Data {
      var bytes = Data()
      while bytes.count < count {
        guard let part = try pipe.read(upToCount: count - bytes.count), !part.isEmpty else {
          throw WorkerError.invalid
        }
        bytes.append(part)
      }
      return bytes
    }
    let header = try read(9)
    guard header.prefix(4) == Data([65, 76, 67, 1]) else { throw WorkerError.invalid }
    let length = header.suffix(4).reduce(0) { $0 * 256 + Int($1) }
    guard length <= limit else { throw WorkerError.invalid }
    return try Frame(code: header[4], body: read(length))
  }
}
