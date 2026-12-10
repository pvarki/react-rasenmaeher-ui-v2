import CryptoKit
import EnrollmentCore
import Foundation
import Security

final class DeviceKeys: KeyProvider {
  private let reference: String

  init(reference: String) {
    self.reference = reference
  }

  /// The Secure Enclave is the secure element and holds EC keys only. iOS has no separate
  /// TEE for app keys. Software keys stay in this app's Keychain.
  func create(algorithm: KeyAlgorithm, protection: KeyProtection) throws -> DeviceKey {
    try remove()
    let key: SecKey?
    switch protection {
    case .secureElement:
      key =
        algorithm == .ecdsaP384 && prefersSecureEnclave
        ? createKey(algorithm, inSecureEnclave: true) : nil
    case .tee:
      key = nil
    case .software:
      key = createKey(algorithm, inSecureEnclave: false)
    }
    guard let key else {
      throw EnrollmentError.HardwareUnavailable
    }
    guard let publicKey = SecKeyCopyPublicKey(key),
      let encoded = SecKeyCopyExternalRepresentation(publicKey, nil)
    else {
      throw EnrollmentError.KeyUnavailable
    }
    return DeviceKey(
      reference: reference, algorithm: algorithm, publicKey: encoded as Data,
      security: try keySecurity(key))
  }

  func signCsr(reference: String, message: Data) throws -> Data {
    let key = try privateKey(reference: reference)
    let attributes = SecKeyCopyAttributes(key) as? [String: Any]
    let isRSA = attributes?[kSecAttrKeyType as String] as? String == kSecAttrKeyTypeRSA as String
    guard
      let signature = SecKeyCreateSignature(
        key, isRSA ? .rsaSignatureMessagePKCS1v15SHA384 : .ecdsaSignatureMessageX962SHA384,
        message as CFData, nil
      )
    else {
      throw EnrollmentError.KeyUnavailable
    }
    return signature as Data
  }

  func privateKey(reference: String) throws -> SecKey {
    guard reference == self.reference, let key = try findKey() else {
      throw EnrollmentError.KeyUnavailable
    }
    _ = try keySecurity(key)
    return key
  }

  func remove() throws {
    let status = SecItemDelete(query as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw EnrollmentError.KeyUnavailable
    }
  }

  /// The references of all saved private keys that start with the prefix.
  static func references(prefix: String) throws -> [String] {
    let lookup: [String: Any] = [
      kSecClass as String: kSecClassKey,
      kSecAttrKeyClass as String: kSecAttrKeyClassPrivate,
      kSecMatchLimit as String: kSecMatchLimitAll,
      kSecReturnAttributes as String: true,
    ]
    var items: CFTypeRef?
    let status = SecItemCopyMatching(lookup as CFDictionary, &items)
    if status == errSecItemNotFound { return [] }
    guard status == errSecSuccess, let items = items as? [[String: Any]] else {
      throw EnrollmentError.KeyUnavailable
    }
    return items.compactMap { item in
      (item[kSecAttrApplicationTag as String] as? Data).map { String(decoding: $0, as: UTF8.self) }
    }.filter { $0.hasPrefix(prefix) }
  }

  private var query: [String: Any] {
    [
      kSecClass as String: kSecClassKey,
      kSecAttrKeyClass as String: kSecAttrKeyClassPrivate,
      kSecAttrApplicationTag as String: Data(reference.utf8),
    ]
  }

  private func findKey() throws -> SecKey? {
    var lookup = query
    lookup[kSecReturnRef as String] = true
    var item: CFTypeRef?
    switch SecItemCopyMatching(lookup as CFDictionary, &item) {
    case errSecItemNotFound:
      return nil
    case errSecSuccess:
      guard let item, CFGetTypeID(item) == SecKeyGetTypeID() else {
        throw EnrollmentError.KeyUnavailable
      }
      return item as! SecKey
    default:
      throw EnrollmentError.KeyUnavailable
    }
  }

  private func keySecurity(_ key: SecKey) throws -> KeySecurity {
    guard let attributes = SecKeyCopyAttributes(key) as? [String: Any] else {
      throw EnrollmentError.HardwareUnavailable
    }
    guard let token = attributes[kSecAttrTokenID as String] else { return .software }
    guard token as? String == kSecAttrTokenIDSecureEnclave as String else {
      throw EnrollmentError.HardwareUnavailable
    }
    return prefersSecureEnclave ? .secureEnclave : .software
  }

  private var prefersSecureEnclave: Bool {
    #if targetEnvironment(simulator)
      false
    #else
      SecureEnclave.isAvailable
    #endif
  }

  private func createKey(_ algorithm: KeyAlgorithm, inSecureEnclave: Bool) -> SecKey? {
    var privateAttributes: [String: Any] = [
      kSecAttrIsPermanent as String: true,
      kSecAttrApplicationTag as String: Data(reference.utf8),
    ]
    var attributes: [String: Any] =
      switch algorithm {
      case .rsa4096:
        [kSecAttrKeyType as String: kSecAttrKeyTypeRSA, kSecAttrKeySizeInBits as String: 4096]
      case .rsa2048:
        [kSecAttrKeyType as String: kSecAttrKeyTypeRSA, kSecAttrKeySizeInBits as String: 2048]
      case .ecdsaP384:
        [
          kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
          kSecAttrKeySizeInBits as String: 384,
        ]
      }
    if inSecureEnclave {
      guard
        let access = SecAccessControlCreateWithFlags(
          nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .privateKeyUsage, nil
        )
      else {
        return nil
      }
      attributes[kSecAttrTokenID as String] = kSecAttrTokenIDSecureEnclave
      privateAttributes[kSecAttrAccessControl as String] = access
    } else {
      privateAttributes[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    }
    attributes[kSecPrivateKeyAttrs as String] = privateAttributes
    return SecKeyCreateRandomKey(attributes as CFDictionary, nil)
  }
}
