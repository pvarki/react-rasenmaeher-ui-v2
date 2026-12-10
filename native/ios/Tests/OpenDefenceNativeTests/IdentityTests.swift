import EnrollmentCore
import XCTest

@testable import OpenDefenceNative

/// The Swift key provider and state storage through the Rust core and its bindings.
final class IdentityTests: XCTestCase {
  private let id = UUID().uuidString
  private lazy var reference = "fi.opendefence.native.test.\(id)"
  private lazy var keys = DeviceKeys(reference: reference)
  private lazy var state = ProtectedState(account: "test-identity-\(id)")
  private lazy var identity = Identity(storage: state, keys: keys)

  /// A self-signed P-384 CA. It signs nothing; the core checks only its form.
  private let rootPem = """
    -----BEGIN CERTIFICATE-----
    MIIBozCCASmgAwIBAgIJAJy4yBM70iPzMAoGCCqGSM49BAMDMCUxIzAhBgNVBAMM
    Gk9wZW5EZWZlbmNlIHVuaXQgdGVzdCByb290MCAXDTI2MTIxMDEzNTMyMVoYDzIx
    MjYxMTE2MTM1MzIxWjAlMSMwIQYDVQQDDBpPcGVuRGVmZW5jZSB1bml0IHRlc3Qg
    cm9vdDB2MBAGByqGSM49AgEGBSuBBAAiA2IABKtjQnYAcVP0EsX9eXARxp3wQc6A
    37l6k4QhfLWrOU42JWBtJBevYv9CvEZqE6d8X/m0Yp9d0DQkIHq5c3jJwXafDpsE
    dqJd4D/WXP10N9ZMwt4Uw0BI0E6qkv6fGSkE1KMjMCEwDwYDVR0TAQH/BAUwAwEB
    /zAOBgNVHQ8BAf8EBAMCAQYwCgYIKoZIzj0EAwMDaAAwZQIwfgvLAYqR2wmOZhm3
    5Gs0mmwEMG3Yw9CgcCU8vVaCJzVFwTWqpJ/AaoQSnOlNwvmfAjEA//sAGwpICZHD
    xNZHurjr6yFd8P+v7iIb/aOoGhUsw2DUPsTwCHJQu4s6SN87Xsih
    -----END CERTIFICATE-----
    """

  override func tearDownWithError() throws {
    try identity.remove()
  }

  func testPrepareCsrMakesASoftwareKeyAndKeepsIt() throws {
    let first = try identity.prepareCsr(commonName: "TESTER1", rootPem: rootPem)
    XCTAssertTrue(first.csrPem.hasPrefix("-----BEGIN CERTIFICATE REQUEST-----"))
    XCTAssertEqual(first.status.phase, .csrReady)
    XCTAssertEqual(first.status.algorithm, .ecdsaP384)
    XCTAssertEqual(first.status.keySecurity, .software)
    XCTAssertEqual(try identity.keyReference(), reference)

    // The same name returns the saved request. A new name keeps the key.
    let again = try identity.prepareCsr(commonName: "TESTER1", rootPem: rootPem)
    XCTAssertEqual(again.csrPem, first.csrPem)
    let renamed = try identity.prepareCsr(commonName: "TESTER2", rootPem: rootPem)
    XCTAssertNotEqual(renamed.csrPem, first.csrPem)
    XCTAssertEqual(try identity.status().commonName, "TESTER2")
  }

  func testRemoveClearsTheKeyAndTheState() throws {
    _ = try identity.prepareCsr(commonName: "TESTER1", rootPem: rootPem)
    try identity.remove()
    XCTAssertEqual(try identity.status().phase, IdentityPhase.none)
    XCTAssertNil(try state.read())
    XCTAssertEqual(try DeviceKeys.references(prefix: reference), [])
  }

  func testABadRootIsRejected() {
    XCTAssertThrowsError(try identity.prepareCsr(commonName: "TESTER1", rootPem: "no root")) {
      XCTAssertEqual($0 as? EnrollmentError, .InvalidCertificate)
    }
  }
}
