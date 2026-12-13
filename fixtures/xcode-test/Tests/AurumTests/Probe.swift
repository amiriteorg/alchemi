import Aurum
import Testing
import XCTest

final class Probe: XCTestCase {
  func testSeededFailure() { XCTAssertEqual(increment(1), 3, "PRIVATE_MESSAGE") }
  func testSkipped() throws { throw XCTSkip("PRIVATE_SKIP") }
}

@Test func startsAtOne() { #expect(increment(0) == 1) }
