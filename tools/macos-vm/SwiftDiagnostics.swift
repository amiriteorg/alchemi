import Foundation

extension SwiftBuild {
  static func signal(_ location: String, kind: String, work: URL, sources: Set<String>) throws
    -> Signal
  {
    let parts = location.components(separatedBy: ":")
    guard parts.count == 3, let line = Int(parts[1]), let column = Int(parts[2]),
      line > 0, column > 0
    else { throw WorkerError.invalid }
    var file = parts[0]
    // Foundation shortens /private/var and /private/tmp in resolved paths.
    let resolved = work.resolvingSymlinksInPath().path
    var roots = [work.path, resolved]
    if resolved.hasPrefix("/var/") || resolved.hasPrefix("/tmp/") {
      roots.append("/private" + resolved)
    }
    for root in roots where file.hasPrefix(root + "/") {
      file = String(file.dropFirst(root.count + 1))
      break
    }
    guard sources.contains(file) else { throw WorkerError.invalid }
    return Signal(file: file, line: line, column: column, kind: kind)
  }

  static func warningKind(_ message: Substring) -> String {
    // Use bracketed compiler identifiers. A user warning may contain any prose.
    let ids = message.split(separator: " ").suffix(2).filter {
      $0.hasPrefix("[") && $0.hasSuffix("]")
    }.joined()
    if ids.contains("[expression_unused_result") { return "unused-result" }
    if ids.contains("[pbd_never_used]") { return "unused-binding" }
    if ids.contains("[availability_deprecated") || ids.contains("[#Deprecated") {
      return "deprecated"
    }
    if [
      "shared_immutable_state_decl", "sendable", "actor_isolat", "concurrency", "data_race",
      "#MutableGlobalVariable", "main_actor",
    ].contains(where: { ids.contains($0) }) {
      return "concurrency"
    }
    return "warning"
  }

  static func diagnostics(_ output: Data, work: URL, sources: Set<String>) throws -> Set<Signal> {
    guard let raw = String(data: output, encoding: .utf8) else { throw WorkerError.invalid }
    // SwiftPM can color diagnostics even through a pipe. Remove SGR before
    // locating the severity marker and reject unsupported terminal controls.
    let text = raw.replacingOccurrences(
      of: #"\x1B\[[0-9;]*m"#, with: "", options: .regularExpression)
    guard !text.contains("\u{1B}") else { throw WorkerError.invalid }
    var warnings = Set<Signal>()
    for row in text.split(whereSeparator: \.isNewline) {
      guard let marker = row.range(of: ": warning:") else { continue }
      let location = row[..<marker.lowerBound]
      guard location.contains(".swift:") || location.hasSuffix(".swift") else { continue }
      let kind = warningKind(row[marker.upperBound...])
      warnings.insert(try signal(String(location), kind: kind, work: work, sources: sources))
    }
    return warnings
  }

  struct Declaration: Decodable {
    let location: String
    let kind: String
    let hints: [String]
    let errors: [String]?
    let error: String?
    func hint() throws -> String {
      guard !kind.isEmpty, hints.count == 1, errors?.isEmpty != false, error == nil
      else { throw WorkerError.invalid }
      switch hints[0] {
      case "unused": return "unused"
      case "assignOnlyProperty": return "write-only"
      case "redundantProtocol": return "redundant-protocol"
      case "redundantPublicAccessibility": return "redundant-public"
      case "superfluousIgnoreCommand": return "stale-ignore"
      case "redundantConformance": return "redundant-conformance"
      case let h where h.hasPrefix("redundantConformance(replace with: '") && h.hasSuffix("')"):
        return "redundant-conformance"
      default: throw WorkerError.invalid
      }
    }
  }
}
