import XCTest

final class GeometryTests: XCTestCase {
    func testSize() {
        XCTAssertEqual(Size.area(4), 16)
        XCTAssertEqual(Size.twice(4), 32)
    }
}
