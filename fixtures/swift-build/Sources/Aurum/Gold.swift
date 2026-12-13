final class Cache {
  static let shared = Cache()
  private var entries = 0
}
func unusedFunction() -> Int { 4 }
func refresh() {
  let discarded = "PRIVATE_LABEL"
  unusedFunction()
}
