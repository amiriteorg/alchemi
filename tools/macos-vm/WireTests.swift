import Foundation

@main struct WireTests {
  static func main() throws {
    precondition(Stage.swiftBuild.rawValue == 10 && Stage.xcodeTest.rawValue == 11)
    precondition(Stage.xcodeTest.outputLimit == 2 * 1024 * 1024)
    for stage in Stage.allCases {
      let frame = Frame(code: stage.rawValue, body: Data(stage.name.utf8))
      let channel = Pipe()
      try frame.send(to: channel.fileHandleForWriting)
      try channel.fileHandleForWriting.close()
      let result = try Frame.receive(from: channel.fileHandleForReading, limit: 32)
      precondition(frame == result)
    }
    let invalid: [[UInt8]] = [
      [], [65, 76], [65, 76, 67, 2, 0, 0, 0, 0, 0],
      [65, 76, 67, 1, 0, 0, 0, 0, 2, 1],
      [65, 76, 67, 1, 0, 0, 0, 0, 3, 1, 2, 3],
    ]
    for bytes in invalid {
      let channel = Pipe()
      try channel.fileHandleForWriting.write(contentsOf: Data(bytes))
      try channel.fileHandleForWriting.close()
      do {
        _ = try Frame.receive(from: channel.fileHandleForReading, limit: 2)
        fatalError("invalid frame accepted")
      } catch WorkerError.invalid {}
    }
    print("VM frame round trips and rejection checks passed")
  }
}
