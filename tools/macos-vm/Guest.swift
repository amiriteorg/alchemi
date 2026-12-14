// Launch once at boot as a dedicated, unprivileged user inside the macOS image.
import Darwin
import Foundation

@main struct Guest {
  static func acceptHost() throws -> FileHandle {
    var virtual = Int32(0)
    var size = MemoryLayout.size(ofValue: virtual)
    guard getuid() != 0, geteuid() != 0,
      sysctlbyname("kern.hv_vmm_present", &virtual, &size, nil, 0) == 0, virtual == 1
    else { throw WorkerError.unavailable }
    let fd = socket(AF_VSOCK, SOCK_STREAM, 0)
    guard fd >= 0 else { throw WorkerError.unavailable }
    defer { close(fd) }
    var address = sockaddr_vm()
    address.svm_len = UInt8(MemoryLayout<sockaddr_vm>.size)
    address.svm_family = sa_family_t(AF_VSOCK)
    address.svm_cid = UInt32.max
    address.svm_port = Frame.port
    var length = socklen_t(address.svm_len)
    let client = withUnsafeMutablePointer(to: &address) { ptr in
      ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { socketAddress -> Int32 in
        guard bind(fd, socketAddress, length) == 0, listen(fd, 1) == 0 else { return -1 }
        return accept(fd, socketAddress, &length)
      }
    }
    guard client >= 0, address.svm_cid == 2, fcntl(client, F_SETFD, FD_CLOEXEC) == 0
    else { throw WorkerError.unavailable }
    return FileHandle(fileDescriptor: client, closeOnDealloc: true)
  }

  static func execute(_ request: Frame) throws -> Frame {
    guard let stage = Stage(rawValue: request.code) else { throw WorkerError.invalid }
    let work = URL(fileURLWithPath: "/private/tmp/alchemi-work")
    try FileManager.default.createDirectory(
      at: work, withIntermediateDirectories: false,
      attributes: [.posixPermissions: 0o700])
    if stage == .xcodeTest {
      alarm(300)
      return Frame(code: 0, body: try XcodeTest.execute(request.body, work: work))
    }
    if stage == .swiftBuild {
      alarm(300)
      return Frame(code: 0, body: try SwiftBuild.execute(request.body, work: work))
    }
    let process = Process()
    process.environment = [
      "PATH": "/opt/alchemi/bin:/usr/bin:/bin", "HOME": "/private/tmp",
      "npm_config_update_notifier": "false",
    ]
    process.currentDirectoryURL = work
    func source(_ name: String) throws -> String {
      // macOS has a sealed system volume. Translate only the trusted harness.
      try String(contentsOfFile: "/opt/alchemi/guest/" + name, encoding: .utf8)
        .replacingOccurrences(of: "/work", with: work.path)
    }
    let node = URL(fileURLWithPath: "/opt/alchemi/bin/node")
    switch stage {
    case .swiftBuild, .xcodeTest: throw WorkerError.invalid
    case .build, .typecheck, .test:
      process.executableURL = node
      process.arguments = ["-e", try source("sandbox.cjs"), stage.name]
    case .node, .nodeAPI:
      process.executableURL = node
      process.arguments = ["-e", try source(stage == .node ? "case.cjs" : "api.cjs")]
    case .nodeTests:
      let main = URL(fileURLWithPath: "/private/tmp/alchemi-suite.cjs")
      try Data(source("suite.cjs").utf8).write(to: main, options: .withoutOverwriting)
      process.executableURL = node
      process.arguments = [main.path]
    case .python, .pythonAPI, .pythonTests:
      let name = stage == .python ? "case.py" : stage == .pythonAPI ? "api.py" : "suite.py"
      process.executableURL = URL(fileURLWithPath: "/opt/alchemi/bin/python3")
      let program = try source(name).replacingOccurrences(
        of: "# insert trusted imports.py", with: source("imports.py"))
      process.arguments = ["-I", "-B", "-c", program]
    }
    let input = URL(fileURLWithPath: "/private/tmp/alchemi-input")
    try request.body.write(to: input, options: .withoutOverwriting)
    let file = try FileHandle(forReadingFrom: input)
    try FileManager.default.removeItem(at: input)
    process.standardInput = file
    process.standardError = FileHandle.nullDevice
    let output = Pipe()
    process.standardOutput = output
    try process.run()
    var bytes = Data()
    let limit = stage.outputLimit
    while let chunk = try output.fileHandleForReading.read(upToCount: limit + 1 - bytes.count),
      !chunk.isEmpty
    {
      bytes.append(chunk)
      guard bytes.count <= limit else { throw WorkerError.invalid }
    }
    process.waitUntilExit()
    guard process.terminationReason == .exit, let code = UInt8(exactly: process.terminationStatus)
    else { throw WorkerError.unavailable }
    return Frame(code: code, body: bytes)
  }

  static func main() {
    do {
      alarm(90)
      let channel = try acceptHost()
      alarm(12)
      let input = try Frame.receive(from: channel, limit: Frame.inputLimit)
      let response = try execute(input)
      try response.send(to: channel)
      try channel.close()
    } catch { exit(125) }
  }
}
