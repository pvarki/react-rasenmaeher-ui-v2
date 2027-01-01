import CryptoKit
import EnrollmentCore
import Foundation
import Security

/// The device key of one deployment. The slot record names the security key slot of a key on a
/// security key, and its public key: a PIV key has no label, so the app keeps the slot to
/// remove the key later.
final class DeviceKeys: KeyProvider {
  private let reference: String
  private let slotRecord: ProtectedState
  /// Where this enrollment keeps the key: on the security key, or else on this device. Decided
  /// at the first key request after a key removal.
  /// The worker queue runs all key calls, one at a time.
  nonisolated(unsafe) private var onCard: Bool?

  init(reference: String) {
    self.reference = reference
    slotRecord = ProtectedState(account: "slot-\(reference)")
  }

  // shortcut: a plugged-in security key always wins, make it a choice of the user or the deployment before a release.
  private func useCard() -> Bool {
    if let onCard { return onCard }
    let attached = SecurityKey.shared.attached()
    onCard = attached
    return attached
  }

  /// The Secure Enclave is the secure element and holds EC keys only. iOS has no separate
  /// TEE for app keys. Software keys stay in this app's Keychain.
  func create(algorithm: KeyAlgorithm, protection: KeyProtection) throws -> DeviceKey {
    if useCard() {
      // The user chose the security key: nothing weaker counts.
      guard protection == .secureElement else { throw EnrollmentError.HardwareUnavailable }
      try remove()
      onCard = true
      let (reference, publicKey) = try SecurityKey.shared.generate(algorithm)
      try slotRecord.write(data: Data("\(reference) \(publicKey.base64EncodedString())".utf8))
      return DeviceKey(
        reference: reference, algorithm: algorithm, publicKey: publicKey, security: .securityKey)
    }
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
    if SecurityKey.isReference(reference) {
      return try SecurityKey.shared.signCsr(reference, message: message)
    }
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
    // The user can plug in or remove the security key before the next key request.
    onCard = nil
    if let saved = try slotRecord.read() {
      // shortcut: an unplugged security key keeps its key, ask the user to plug it in before a release.
      let parts = String(decoding: saved, as: UTF8.self).split(separator: " ").map(String.init)
      if parts.count == 2, let publicKey = Data(base64Encoded: parts[1]) {
        try? SecurityKey.shared.clear(parts[0], publicKey: publicKey)
      }
      try slotRecord.remove()
    }
    let status = SecItemDelete(query as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw EnrollmentError.KeyUnavailable
    }
  }

  // Unscoped searches also include com.apple.token and can prompt for access.
  private static var deviceKeys: [String: Any] {
    var keys: [String: Any] = [
      kSecClass as String: kSecClassKey,
      kSecAttrKeyClass as String: kSecAttrKeyClassPrivate,
    ]
    keys[kSecAttrAccessGroup as String] = Bundle.main.object(forInfoDictionaryKey: "DeviceKeyGroup")
    return keys
  }

  /// The references of all saved private keys that start with the prefix.
  static func references(prefix: String) throws -> [String] {
    var lookup = deviceKeys
    lookup[kSecMatchLimit as String] = kSecMatchLimitAll
    lookup[kSecReturnAttributes as String] = true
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
    var lookup = Self.deviceKeys
    lookup[kSecAttrApplicationTag as String] = Data(reference.utf8)
    return lookup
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
