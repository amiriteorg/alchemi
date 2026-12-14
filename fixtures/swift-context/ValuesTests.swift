import XCTest

final class ValuesTests: XCTestCase {
    func testReading() {
        var weak = Reading()
        weak.score = nil
        XCTAssertNil(number(nil))
    }
}
