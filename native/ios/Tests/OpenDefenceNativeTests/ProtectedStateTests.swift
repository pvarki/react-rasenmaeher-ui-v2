import XCTest

@testable import OpenDefenceNative

final class ProtectedStateTests: XCTestCase {
  private lazy var state = ProtectedState(account: "test-\(UUID().uuidString)")

  override func tearDownWithError() throws {
    try state.remove()
  }

  func testAValueIsWrittenReplacedAndRemoved() throws {
    XCTAssertNil(try state.read())
    try state.write(data: Data("one".utf8))
    XCTAssertEqual(try state.read(), Data("one".utf8))
    try state.write(data: Data("two".utf8))
    XCTAssertEqual(try state.read(), Data("two".utf8))
    try state.remove()
    XCTAssertNil(try state.read())
  }

  func testEachAccountHasItsOwnValue() throws {
    let other = ProtectedState(account: "test-\(UUID().uuidString)")
    defer { try? other.remove() }
    try state.write(data: Data("mine".utf8))
    XCTAssertNil(try other.read())
  }
}
