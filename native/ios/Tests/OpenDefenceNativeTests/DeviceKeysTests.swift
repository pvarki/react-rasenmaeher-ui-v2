import EnrollmentCore
import Security
import XCTest

@testable import OpenDefenceNative

/// The simulator has no Secure Enclave, so these tests use software keys in the keychain.
final class DeviceKeysTests: XCTestCase {
  private let reference = "fi.opendefence.native.test.\(UUID().uuidString)"
  private lazy var keys = DeviceKeys(reference: reference)

  override func tearDownWithError() throws {
    try keys.remove()
  }

  func testASoftwareKeySignsTheCsrMessage() throws {
    let key = try keys.create(algorithm: .ecdsaP384, protection: .software)
    XCTAssertEqual(key.reference, reference)
    XCTAssertEqual(key.security, .software)
    // An uncompressed P-384 point.
    XCTAssertEqual(key.publicKey.count, 97)

    let message = Data("csr".utf8)
    let signature = try keys.signCsr(reference: reference, message: message)
    let attributes: [String: Any] = [
      kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
      kSecAttrKeyClass as String: kSecAttrKeyClassPublic,
    ]
    let publicKey = try XCTUnwrap(
      SecKeyCreateWithData(key.publicKey as CFData, attributes as CFDictionary, nil))
    XCTAssertTrue(
      SecKeyVerifySignature(
        publicKey, .ecdsaSignatureMessageX962SHA384, message as CFData, signature as CFData, nil))
  }

  func testTheSimulatorOffersNoHardwareKey() {
    XCTAssertThrowsError(try keys.create(algorithm: .ecdsaP384, protection: .secureElement)) {
      XCTAssertEqual($0 as? EnrollmentError, .HardwareUnavailable)
    }
    XCTAssertThrowsError(try keys.create(algorithm: .ecdsaP384, protection: .tee))
  }

  func testAKeyAnswersOnlyToItsOwnReference() throws {
    _ = try keys.create(algorithm: .ecdsaP384, protection: .software)
    XCTAssertThrowsError(try keys.privateKey(reference: reference + ".other")) {
      XCTAssertEqual($0 as? EnrollmentError, .KeyUnavailable)
    }
    XCTAssertEqual(try DeviceKeys.references(prefix: reference), [reference])
  }

  func testRemoveDeletesTheKey() throws {
    _ = try keys.create(algorithm: .ecdsaP384, protection: .software)
    try keys.remove()
    XCTAssertThrowsError(try keys.privateKey(reference: reference))
    XCTAssertEqual(try DeviceKeys.references(prefix: reference), [])
    // A second removal finds nothing and succeeds.
    try keys.remove()
  }
}
