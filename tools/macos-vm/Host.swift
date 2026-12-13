// Trusted companion to the Rust CLI, installed beside it on Apple silicon.
import CryptoKit
import Foundation
import Virtualization

struct Base {
  let directory: URL
  let names = ["hardware.bin", "machine.bin", "auxiliary.bin", "disk.img"]

  // Fingerprint the actual clone, before attaching its writable storage.
  func identity() throws -> String {
    var hash = SHA256()
    hash.update(data: Data("alchemi-macos-v1".utf8))
    for name in names {
      let url = directory.appendingPathComponent(name)
      guard
        try url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey]).isRegularFile
          == true,
        try url.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink != true
      else { throw WorkerError.invalid }
      let file = try FileHandle(forReadingFrom: url)
      defer { try? file.close() }
      var part = SHA256()
      while let chunk = try autoreleasepool(invoking: { try file.read(upToCount: 4 * 1024 * 1024) }
      ),
        !chunk.isEmpty
      { part.update(data: chunk) }
      hash.update(data: Data(part.finalize()))
    }
    return "sha256:" + hash.finalize().map { String(format: "%02x", $0) }.joined()
  }

  func clone(into destination: URL) throws -> Base {
    for name in names {
      let from = directory.appendingPathComponent(name)
      let to = destination.appendingPathComponent(name)
      guard clonefile(from.path, to.path, UInt32(CLONE_NOFOLLOW)) == 0 else {
        throw WorkerError.unavailable
      }
    }
    return Base(directory: destination)
  }

  @MainActor func configuration() throws -> VZVirtualMachineConfiguration {
    let config = VZVirtualMachineConfiguration()
    let platform = VZMacPlatformConfiguration()
    func bytes(_ name: String) throws -> Data {
      let data = try Data(contentsOf: directory.appendingPathComponent(name))
      guard data.count <= 1024 * 1024 else { throw WorkerError.invalid }
      return data
    }
    guard let hardware = try VZMacHardwareModel(dataRepresentation: bytes("hardware.bin")),
      hardware.isSupported,
      let machine = try VZMacMachineIdentifier(dataRepresentation: bytes("machine.bin"))
    else { throw WorkerError.unavailable }
    platform.hardwareModel = hardware
    platform.machineIdentifier = machine
    platform.auxiliaryStorage = VZMacAuxiliaryStorage(
      url: directory.appendingPathComponent("auxiliary.bin"))
    config.platform = platform
    config.bootLoader = VZMacOSBootLoader()
    config.cpuCount = 2
    config.memorySize = 4 * 1024 * 1024 * 1024
    let disk = try VZDiskImageStorageDeviceAttachment(
      url: directory.appendingPathComponent("disk.img"), readOnly: false)
    config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
    config.networkDevices = []
    config.directorySharingDevices = []
    config.socketDevices = [VZVirtioSocketDeviceConfiguration()]
    let graphics = VZMacGraphicsDeviceConfiguration()
    graphics.displays = [
      VZMacGraphicsDisplayConfiguration(widthInPixels: 1024, heightInPixels: 768, pixelsPerInch: 80)
    ]
    config.graphicsDevices = [graphics]
    try config.validate()
    return config
  }
}

@main struct Host {
  @MainActor static func execute(_ base: Base, _ stage: Stage) async throws -> Frame {
    let vm = VZVirtualMachine(configuration: try base.configuration())
    try await vm.start()
    do {
      guard let socket = vm.socketDevices.first as? VZVirtioSocketDevice else {
        throw WorkerError.unavailable
      }
      for _ in 0..<240 {
        if let connection = try? await socket.connect(toPort: Frame.port) {
          let result = try withExtendedLifetime(connection) {
            let fd = connection.fileDescriptor
            let flags = fcntl(fd, F_GETFL)
            guard flags >= 0, fcntl(fd, F_SETFL, flags & ~O_NONBLOCK) == 0 else {
              throw WorkerError.unavailable
            }
            let channel = FileHandle(fileDescriptor: fd, closeOnDealloc: false)
            // The CLI backs stdin with a private anonymous regular file.
            let file = FileHandle.standardInput
            let count = try file.seekToEnd()
            guard count > 0, count <= UInt64(Frame.inputLimit) else { throw WorkerError.invalid }
            try file.seek(toOffset: 0)
            guard let input = try file.readToEnd(), input.count == Int(count) else {
              throw WorkerError.invalid
            }
            try Frame(code: stage.rawValue, body: input).send(to: channel)
            return try Frame.receive(from: channel, limit: stage.outputLimit)
          }
          guard [0, 20, 22, 23, 124, 125].contains(result.code) else { throw WorkerError.invalid }
          try await vm.stop()
          return result
        }
        try await Task.sleep(for: .milliseconds(250))
      }
      throw WorkerError.unavailable
    } catch {
      if vm.canStop { try? await vm.stop() }
      throw error
    }
  }

  @MainActor static func main() async {
    let args = CommandLine.arguments
    do {
      if args.count == 3 && args[1] == "--identity" {
        print(try Base(directory: URL(fileURLWithPath: args[2])).identity())
        return
      }
      guard args.count == 4, args[1].hasPrefix("/"),
        let stage = Stage.allCases.first(where: { $0.name == args[3] })
      else { throw WorkerError.invalid }
      alarm(stage == .swiftBuild ? 410 : 115)
      let base = Base(directory: URL(fileURLWithPath: args[1]))
      let directory = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
        .appendingPathComponent(UUID().uuidString)
      try FileManager.default.createDirectory(
        at: directory, withIntermediateDirectories: false,
        attributes: [.posixPermissions: 0o700])
      defer { try? FileManager.default.removeItem(at: directory) }
      let clone = try base.clone(into: directory)
      guard try clone.identity() == args[2] else { throw WorkerError.invalid }
      let result = try await execute(clone, stage)
      try FileManager.default.removeItem(at: directory)
      try FileHandle.standardOutput.write(contentsOf: result.body)
      exit(Int32(result.code))
    } catch {
      exit(125)
    }
  }
}
