import CryptoKit
import Foundation
import Security

/// The token keychain is system-wide. Permit only the selected key during a TLS challenge.
/// The shared group contains no PIN, private key or certificate.
enum PIVAccess {
  static let driver = "fi.opendefence.enroll.rmapi.PIVToken"

  static func tag(reference: String, certificate: Data) -> Data {
    Data(reference.utf8) + Data(SHA256.hash(data: certificate))
  }

  private static var query: [CFString: Any]? {
    guard let group = Bundle.main.object(forInfoDictionaryKey: "PIVAccessGroup") as? String,
      !group.isEmpty
    else { return nil }
    return [
      kSecClass: kSecClassGenericPassword, kSecAttrAccessGroup: group,
      kSecAttrService: driver, kSecAttrAccount: "tls",
    ]
  }

  // The host and the independently launched token extension need the same opt-in.
  private static var preference: [CFString: Any]? {
    guard var item = query else { return nil }
    item[kSecAttrAccount] = "enabled"
    return item
  }

  static var enabled: Bool {
    guard let item = preference else { return false }
    return SecItemCopyMatching(item as CFDictionary, nil) == errSecSuccess
  }

  static func setEnabled(_ enabled: Bool) -> Bool {
    guard var item = preference else { return false }
    if !enabled {
      let status = SecItemDelete(item as CFDictionary)
      return status == errSecSuccess || status == errSecItemNotFound
    }
    item[kSecValueData] = Data([1])
    item[kSecAttrAccessible] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    let status = SecItemAdd(item as CFDictionary, nil)
    return status == errSecSuccess || status == errSecDuplicateItem
  }

  static func allow(_ tag: Data) -> Bool {
    guard enabled else { return false }
    guard var item = query else { return false }
    SecItemDelete(item as CFDictionary)
    item[kSecValueData] = tag
    item[kSecAttrAccessible] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
  }

  static func revoke() {
    if let query { SecItemDelete(query as CFDictionary) }
  }

  static func permits(_ tag: Data) -> Bool {
    guard enabled, var item = query else { return false }
    item[kSecReturnAttributes] = true
    item[kSecReturnData] = true
    var result: CFTypeRef?
    guard SecItemCopyMatching(item as CFDictionary, &result) == errSecSuccess,
      let attributes = result as? [CFString: Any]
    else { return false }
    return matches(attributes, tag: tag, now: Date())
  }

  static func matches(_ attributes: [CFString: Any], tag: Data, now: Date) -> Bool {
    guard let created = attributes[kSecAttrCreationDate] as? Date,
      attributes[kSecValueData] as? Data == tag
    else { return false }
    return (0..<15).contains(now.timeIntervalSince(created))
  }
}

enum PIVAlgorithm: UInt8 {
  case p384 = 0x14
  case rsa2048 = 0x07
  case rsa4096 = 0x16

  init?(type: String, bits: Int) {
    if type == kSecAttrKeyTypeECSECPrimeRandom as String, bits == 384 {
      self = .p384
    } else if type == kSecAttrKeyTypeRSA as String, bits == 2048 {
      self = .rsa2048
    } else if type == kSecAttrKeyTypeRSA as String, bits == 4096 {
      self = .rsa4096
    } else {
      return nil
    }
  }

  var primitive: SecKeyAlgorithm { self == .p384 ? .ecdsaSignatureDigestX962 : .rsaSignatureRaw }

  func accepts(_ length: Int) -> Bool {
    switch self {
    case .p384: return length == 32 || length == 48
    case .rsa2048: return length == 256
    case .rsa4096: return length == 512
    }
  }
}
