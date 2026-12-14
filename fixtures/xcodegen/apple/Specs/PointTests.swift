import XCTest

final class PointTests: XCTestCase {
    func testX() {
        let point = Point(x: 3)
        XCTAssertEqual(point.x, 3)
    }
}
