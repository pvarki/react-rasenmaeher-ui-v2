import EnrollmentCore
import Security
import XCTest
import YubiKit

@testable import OpenDefenceNative

/// The security key code that runs without a security key.
final class SecurityKeyTests: XCTestCase {
  /// A card key that a software key backs. The software key gets only the two requests that a
  /// card can answer. These tests fail when a new iOS changes the private key descriptor.
  private func cardKey(_ type: CFString, _ bits: Int) throws -> (SecKey, SecKey) {
    let software = try XCTUnwrap(
      SecKeyCreateRandomKey(
        [kSecAttrKeyType: type, kSecAttrKeySizeInBits: bits] as CFDictionary, nil))
    let publicKey = try XCTUnwrap(SecKeyCopyPublicKey(software))
    let primitive: SecKeyAlgorithm =
      type == kSecAttrKeyTypeECSECPrimeRandom ? .ecdsaSignatureDigestX962 : .rsaSignatureRaw
    let card = try CardKey.make(publicKey: publicKey) { input in
      guard let signature = SecKeyCreateSignature(software, primitive, input as CFData, nil) else {
        throw EnrollmentError.KeyUnavailable
      }
      return signature as Data
    }
    return (card, publicKey)
  }

  private func check(_ key: (SecKey, SecKey), _ algorithm: SecKeyAlgorithm) throws {
    let message = Data("message".utf8) as CFData
    var error: Unmanaged<CFError>?
    let signature = try XCTUnwrap(
      SecKeyCreateSignature(key.0, algorithm, message, &error),
      String(describing: error?.takeRetainedValue()))
    XCTAssertTrue(SecKeyVerifySignature(key.1, algorithm, message, signature, nil))
  }

  func testAP384CardKeySignsThroughTheDigestRequest() throws {
    let key = try cardKey(kSecAttrKeyTypeECSECPrimeRandom, 384)
    try check(key, .ecdsaSignatureMessageX962SHA384)
    try check(key, .ecdsaSignatureMessageX962SHA256)
    XCTAssertEqual(SecKeyCopyPublicKey(key.0), key.1)
  }

  func testRSACardKeysSignThroughTheRawRequest() throws {
    for bits in [4096, 2048] {
      let key = try cardKey(kSecAttrKeyTypeRSA, bits)
      try check(key, .rsaSignatureMessagePKCS1v15SHA384)
      try check(key, .rsaSignatureMessagePSSSHA256)
      try check(key, .rsaSignatureMessagePSSSHA384)
    }
  }

  func testAP256CardKeyIsRefused() throws {
    let software = try XCTUnwrap(
      SecKeyCreateRandomKey(
        [kSecAttrKeyType: kSecAttrKeyTypeECSECPrimeRandom, kSecAttrKeySizeInBits: 256]
          as CFDictionary, nil))
    XCTAssertThrowsError(
      try CardKey.make(publicKey: try XCTUnwrap(SecKeyCopyPublicKey(software))) { $0 })
  }

  func testAFailedCardSignatureFailsTheRequest() throws {
    let software = try XCTUnwrap(
      SecKeyCreateRandomKey(
        [kSecAttrKeyType: kSecAttrKeyTypeECSECPrimeRandom, kSecAttrKeySizeInBits: 384]
          as CFDictionary, nil))
    let card = try CardKey.make(publicKey: try XCTUnwrap(SecKeyCopyPublicKey(software))) { _ in
      throw EnrollmentError.KeyUnavailable
    }
    XCTAssertNil(
      SecKeyCreateSignature(card, .ecdsaSignatureMessageX962SHA384, Data("m".utf8) as CFData, nil))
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
    (0..<20).forEach { _ in prompt.press("9") }
    XCTAssertEqual(prompt.entered.count, 16)
  }
}
