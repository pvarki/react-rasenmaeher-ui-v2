import EnrollmentCore
import Security
import XCTest
import YubiKit

@testable import OpenDefenceNative

/// The security key code that runs without a security key.
final class SecurityKeyTests: XCTestCase {
  func testTokenKeyMatchesOnlyItsCardSlotAndCertificate() {
    let der = Data([1, 2, 3])
    let tag = PIVAccess.tag(reference: "piv:123:85", certificate: der)
    XCTAssertEqual(tag, PIVAccess.tag(reference: "piv:123:85", certificate: der))
    XCTAssertNotEqual(tag, PIVAccess.tag(reference: "piv:321:85", certificate: der))
    XCTAssertNotEqual(tag, PIVAccess.tag(reference: "piv:123:84", certificate: der))
    XCTAssertNotEqual(tag, PIVAccess.tag(reference: "piv:123:85", certificate: Data([4])))
  }

  func testTokenPermissionRequiresTheSameTagAndAFreshChallenge() {
    let now = Date()
    let tag = Data([1])
    let item: [CFString: Any] = [kSecValueData: tag, kSecAttrCreationDate: now]
    XCTAssertTrue(PIVAccess.matches(item, tag: tag, now: now))
    XCTAssertFalse(PIVAccess.matches(item, tag: Data([2]), now: now))
    XCTAssertFalse(PIVAccess.matches(item, tag: tag, now: now.addingTimeInterval(-1)))
    XCTAssertFalse(PIVAccess.matches(item, tag: tag, now: now.addingTimeInterval(15)))
    XCTAssertFalse(PIVAccess.matches([:], tag: tag, now: now))
  }

  func testTokenAcceptsOnlySupportedKeysAndSignatureInputs() {
    let ec = kSecAttrKeyTypeECSECPrimeRandom as String
    let rsa = kSecAttrKeyTypeRSA as String
    XCTAssertNil(PIVAlgorithm(type: ec, bits: 256))
    XCTAssertNil(PIVAlgorithm(type: rsa, bits: 1024))
    XCTAssertNil(PIVAlgorithm(type: "unknown", bits: 384))
    XCTAssertEqual(PIVAlgorithm(type: ec, bits: 384), .p384)
    XCTAssertEqual(PIVAlgorithm.p384.primitive, .ecdsaSignatureDigestX962)
    XCTAssertTrue(PIVAlgorithm.p384.accepts(32))
    XCTAssertTrue(PIVAlgorithm.p384.accepts(48))
    XCTAssertFalse(PIVAlgorithm.p384.accepts(256))
    for (bits, algorithm) in [(2048, PIVAlgorithm.rsa2048), (4096, .rsa4096)] {
      XCTAssertEqual(PIVAlgorithm(type: rsa, bits: bits), algorithm)
      XCTAssertEqual(algorithm.primitive, .rsaSignatureRaw)
      XCTAssertTrue(algorithm.accepts(bits / 8))
      XCTAssertFalse(algorithm.accepts(bits / 8 - 1))
    }
  }

  func testOnlyRetiredSlotReferencesParse() throws {
    let (serial, slot) = try SecurityKey.parse("piv:12345678:8a")
    XCTAssertEqual(serial, 12_345_678)
    XCTAssertEqual(slot, .retired9)
    for bad in [
      "piv:12345678:9a", "piv:12345678:96", "piv:x:82", "piv:1:82:3", "key:1:82", "piv:1:",
    ] {
      XCTAssertThrowsError(try SecurityKey.parse(bad), bad)
    }
  }

  func testCertificateNamesReadTheCommonNamesAndTheEnd() throws {
    // The self-signed root of IdentityTests, valid until 2126-11-16 13:53:21 UTC.
    let base64 = """
      MIIBozCCASmgAwIBAgIJAJy4yBM70iPzMAoGCCqGSM49BAMDMCUxIzAhBgNVBAMM\
      Gk9wZW5EZWZlbmNlIHVuaXQgdGVzdCByb290MCAXDTI2MTIxMDEzNTMyMVoYDzIx\
      MjYxMTE2MTM1MzIxWjAlMSMwIQYDVQQDDBpPcGVuRGVmZW5jZSB1bml0IHRlc3Qg\
      cm9vdDB2MBAGByqGSM49AgEGBSuBBAAiA2IABKtjQnYAcVP0EsX9eXARxp3wQc6A\
      37l6k4QhfLWrOU42JWBtJBevYv9CvEZqE6d8X/m0Yp9d0DQkIHq5c3jJwXafDpsE\
      dqJd4D/WXP10N9ZMwt4Uw0BI0E6qkv6fGSkE1KMjMCEwDwYDVR0TAQH/BAUwAwEB\
      /zAOBgNVHQ8BAf8EBAMCAQYwCgYIKoZIzj0EAwMDaAAwZQIwfgvLAYqR2wmOZhm3\
      5Gs0mmwEMG3Yw9CgcCU8vVaCJzVFwTWqpJ/AaoQSnOlNwvmfAjEA//sAGwpICZHD\
      xNZHurjr6yFd8P+v7iIb/aOoGhUsw2DUPsTwCHJQu4s6SN87Xsih
      """
    let names = try XCTUnwrap(certificateNames(try XCTUnwrap(Data(base64Encoded: base64))))
    XCTAssertEqual(names.subject, "OpenDefence unit test root")
    XCTAssertEqual(names.issuer, "OpenDefence unit test root")
    XCTAssertEqual(names.notAfter, Date(timeIntervalSince1970: 4_950_510_801))
    XCTAssertNil(certificateNames(Data([0x30, 0x00])))
  }

  #if targetEnvironment(simulator)
    func testDisablingSecurityKeyRevokesAccess() throws {
      let key = SecurityKey.shared
      let previous = PIVAccess.enabled
      defer { try? key.setEnabled(previous) }
      let tag = Data([42])
      try key.setEnabled(false)
      XCTAssertFalse(PIVAccess.enabled)
      XCTAssertFalse(PIVAccess.allow(tag))
      try key.setEnabled(true)
      XCTAssertTrue(PIVAccess.enabled)
      XCTAssertTrue(PIVAccess.allow(tag))
      XCTAssertTrue(PIVAccess.permits(tag))
      try key.setEnabled(false)
      XCTAssertFalse(PIVAccess.permits(tag))
      XCTAssertFalse(key.attached())
      XCTAssertThrowsError(try key.privateKey("piv:1:82", tag: tag, expected: Data())) {
        guard case EnrollmentError.HardwareUnavailable = $0 else {
          return XCTFail("Unexpected error: \($0)")
        }
      }
    }
  #endif

  func testTheSimulatorSeesNoSecurityKey() {
    #if targetEnvironment(simulator)
      XCTAssertFalse(SecurityKey.shared.attached())
      XCTAssertFalse(SecurityKey.shared.present("piv:1:82"))
    #endif
  }

  @MainActor func testTheKeypadBuildsThePin() {
    let prompt = PinPrompt(message: "PIN") { _ in }
    prompt.loadViewIfNeeded()
    ["1", "2", "\u{232B}", "3"].forEach(prompt.press)
    XCTAssertEqual(prompt.entered, "13")
    for _ in 0..<20 { prompt.press("9") }
    XCTAssertEqual(prompt.entered.count, 16)
  }
}
